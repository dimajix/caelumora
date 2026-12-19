//! A session (issue 88): the container of one interaction - who takes part, its channels, how
//! private it is, the workspace it is done in and the project its results go to - and its changes.

use crate::actor::ActorId;
use crate::approval::ApprovalRule;
use crate::channel::{ChannelId, Participant};
use crate::component::ComponentConfig;
use crate::group::GroupId;
use crate::privacy::PrivacyConfig;
use crate::project::{Project, ProjectId};
use crate::query::{Field, Filter};
use crate::scope::{Holder, LiesIn, Scope};
use crate::security::{AclEntry, Grant, Secured, SecuredMut, SecurityAttributes, Subject};
use crate::store::{EntityKind, NoEntity, StoreRecord, Stored, Updatable};
use crate::value::language::Language;
use crate::value::name::{Name, Named};
use crate::value::text::{Briefing, Summary};
use crate::value::time_zone::TimeZone;
use crate::value::ValueError;
use crate::workspace::WorkspaceId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SessionUpdateEvent {
    /// Its channels are to be held in another language, or in none in
    /// particular, where they hold none of their own (issue 425); made into
    /// a language as the change is applied.
    LanguageChanged(Option<String>),
    /// It is to be held in another time zone, or with `None` in UTC (issue
    /// 424); made into a time zone as the change is applied.
    TimeZoneChanged(Option<String>),
    /// The session's privacy policy changed (issue 134).
    PrivacyChanged(PrivacyConfig),
    /// Its rules on tool calls changed (issue 13), as they now stand.
    ApprovalRulesChanged(Vec<ApprovalRule>),
    /// What it is for changed (issue 245), as it now stands.
    PurposeChanged { summary: Option<String>, briefing: Option<String> },
    /// A workspace was attached, or the one attached taken away (issue
    /// 253), as it now stands.
    WorkspaceChanged(Option<WorkspaceId>),
    /// It was put into another project, or taken out into its own (issue
    /// 467): the project its results go to from now on.
    ProjectChanged(ProjectId),
    /// Someone was taken in after it was built (issue 221): by whoever may
    /// change it, or by themselves, where an entry let them join.
    ParticipantJoined(Participant),
    /// Someone was let go (issue 590): by whoever may change it, or by their own act.
    ParticipantLeft(ActorId),
}

define_id!(SessionId);

/// A session was started: its channels run (`EntityChange::Custom`, issue
/// 323).
pub const STARTED: &str = "started";

/// A session was stopped for everyone in it (`EntityChange::Custom`).
pub const STOPPED: &str = "stopped";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    /// What it is called (issue 248): a name it could be looked up by.
    pub name: Name,
    /// What it is for, in a line (issue 245); `None` if nobody said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    /// What an agent should know before it works in any of
    /// the session's channels (issue 245), given to
    /// the agents whose personality wires in the
    /// component `channel_briefing`; `None` if nobody wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefing: Option<Briefing>,
    /// The language its channels are held in where they hold none of their
    /// own (issue 425, `Channel::effective_language`); `None` if it is held
    /// in none in particular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// The time zone the times its agents are given are written in (issue
    /// 424, `effective_time_zone`); `None` for UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<TimeZone>,
    pub participants: Vec<Participant>,
    /// The session's channels by id, in order; each is a document of its own
    /// (issue 70).
    pub channels: Vec<ChannelId>,
    /// The session's components, copied from its template when it was created, so that a running
    /// session keeps its set: the user commands it has beside the global ones (issue 28), the one
    /// facet the kernel builds of them (`CommandExecutor::COMPONENT_FACETS`).
    pub components: ComponentConfig,
    /// Whom the session lets read what was said in it (issue 134).
    #[serde(default)]
    pub privacy: PrivacyConfig,
    /// What the session restricts of the tool calls made in any of its
    /// channels (issue 13): rules that ask or deny, copied from its
    /// template when it was created and set by whoever may change it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_rules: Vec<ApprovalRule>,
    /// The workspace its people and agents share in all its channels (issue
    /// 253), at most one; attached by whoever may change the session. Which
    /// of its channels may use it, the workspace's classification decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The project its results go to (issue 467): its own, lying in its
    /// scope, or a shared one it lies in.
    pub project: ProjectId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub security_attributes: SecurityAttributes,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl Stored for Session {
    const KIND: EntityKind = EntityKind::new("session");
    type Id = SessionId;
    type Within = NoEntity;
    type Field = SessionField;

    fn id(&self) -> SessionId {
        self.id
    }

    fn address(&self) -> SessionId {
        self.id()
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
}

impl Named for Session {
    fn rename(&mut self, name: Name) {
        self.name = name;
    }
}

/// What a change of the session says is made into its values here (issue
/// 248).
impl Updatable for Session {
    type Update = SessionUpdateEvent;

    fn apply(&mut self, event: &SessionUpdateEvent) -> Result<(), ValueError> {
        match event {
            SessionUpdateEvent::LanguageChanged(language) => {
                self.language = Language::optional(language.as_deref())?
            }
            SessionUpdateEvent::TimeZoneChanged(zone) => {
                self.time_zone = TimeZone::optional(zone.as_deref())?
            }
            SessionUpdateEvent::PrivacyChanged(privacy) => self.privacy = *privacy,
            SessionUpdateEvent::ApprovalRulesChanged(rules) => self.approval_rules = rules.clone(),
            SessionUpdateEvent::PurposeChanged { summary, briefing } => {
                self.set_purpose(summary.as_deref(), briefing.as_deref())?
            }
            SessionUpdateEvent::WorkspaceChanged(workspace) => self.workspace = *workspace,
            SessionUpdateEvent::ProjectChanged(project) => self.project = *project,
            // What a join and a leave mean, as the domain's rule of each update is; nothing in the
            // kernel applies them today - a participant comes and goes by `take_in` and `let_go`,
            // and announcing it was the business of whoever took them in or let them go.
            SessionUpdateEvent::ParticipantJoined(participant) => {
                self.take_in(participant.clone());
            }
            SessionUpdateEvent::ParticipantLeft(actor) => {
                self.let_go(*actor);
            }
        }
        Ok(())
    }
}

impl Session {
    /// The time zone the session is held in (issue 424): its own, else UTC -
    /// never the server's, which is the deployment's and would make what a
    /// model is given depend on the machine.
    pub fn effective_time_zone(&self) -> TimeZone {
        self.time_zone.unwrap_or(TimeZone::UTC)
    }

    /// The attributes of a new session `id` of `owner`: read by its
    /// members, whoever they are at the time (issue 23) - the group of its
    /// participants, stored with it (`Group::of_session`) -, and granting
    /// what `access` grants besides, such as whom it lets join (issue 221).
    pub fn attributes_of(id: SessionId, owner: ActorId, access: &[AclEntry]) -> SecurityAttributes {
        let attributes = SecurityAttributes::owned_by(owner)
            .granting(Subject::Group(GroupId::of_session(id)), Grant::Read);
        SecurityAttributes {
            acl: attributes.acl.into_iter().chain(access.iter().copied()).collect(),
            ..attributes
        }
    }

    /// The own project the session is made with (issue 467), the one it lies in (`project`): its
    /// owner's, in its scope, read by its participants (`Project::own_of`). Stores nothing: the
    /// session's lifecycle makes it with the session.
    pub fn own_project(&self) -> Project {
        Project::own_as(self.project, self.id, self.security_attributes.owner_id)
    }

    /// A new own project of the session (issue 467): its owner's, in its scope, read by its
    /// participants (`Project::own_of`). Each call makes another, with an id of its own, and
    /// stores nothing: the one stored is found as it lies in its scope (`LiesIn<Session>`).
    pub fn new_own_project(&self) -> Project {
        Project::own_of(self.id, self.security_attributes.owner_id)
    }

    /// Says what the session is for (issue 245): `summary` and `briefing`
    /// replace what it said - a missing or empty one removes it.
    ///
    /// # Errors
    /// `ValueError` for the first that does not fit; the session is then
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

    /// Takes `participant` in (issue 221), unless it takes part already; the group of its
    /// participants follows it where it is stored (`Group::of_session`). Their invitation is used
    /// up (`SecurityAttributes::use_up_invitation`). Whether they may is asked before. Answers
    /// whether they were listed anew: only then is a join announced (issue 564).
    pub fn take_in(&mut self, participant: Participant) -> bool {
        let actor = participant.actor_id();
        self.security_attributes.use_up_invitation(actor);
        let anew = !self.takes_part(actor);
        if anew {
            self.participants.push(participant);
        }
        anew
    }

    /// Undoes taking `actor` in (`take_in`), as `before` - the session as it was before - had them
    /// (issue 590): out of its participants unless listed before, and their invitation given back
    /// if it was there. Nothing if they were let go meanwhile (`let_go`): who let them go decided.
    /// Nothing else of the session is set back, so that what changed meanwhile stays. Answers
    /// whether they were taken out of its participants: only then is a leave announced.
    pub fn undo_take_in(&mut self, actor: ActorId, before: &Session) -> bool {
        if !self.takes_part(actor) {
            return false;
        }
        let unlisted = !before.takes_part(actor);
        if unlisted {
            self.participants.retain(|p| p.actor_id() != actor);
        }
        self.security_attributes.give_back_invitation(actor, &before.security_attributes);
        unlisted
    }

    /// Lets `actor` go (issue 590): out of its participants, whom the group of its participants
    /// lets go before it is stored (issue 679). Their invitation stays used up: coming back takes
    /// an entry that is not. `None` if they take no part: only then is no leave announced.
    pub fn let_go(&mut self, actor: ActorId) -> Option<Participant> {
        let index = self.participants.iter().position(|p| p.actor_id() == actor)?;
        Some(self.participants.remove(index))
    }

    /// Whether `actor` is one of its participants.
    pub fn takes_part(&self, actor: ActorId) -> bool {
        self.participants.iter().any(|participant| participant.actor_id() == actor)
    }
}

/// What a query of sessions may name (issue 293). `Participant` is an
/// element of `Participants`, the whole of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionField {
    /// Its participants.
    Participants,
    /// A participant, within `Participants`.
    Participant,
    /// The project its results go to (issue 467).
    Project,
}

impl Field for SessionField {
    fn path(self) -> &'static [&'static str] {
        match self {
            SessionField::Participants => &["participants"],
            SessionField::Participant => &[],
            SessionField::Project => &["project"],
        }
    }
}

/// What lies in its scope goes with the session: its agents, workspaces, its channels' scopes, its
/// own project and the groups of its participants.
impl Holder for Session {
    fn holds(&self) -> Scope {
        Scope::SessionScope { session_id: self.id }
    }

    fn holder_id(scope: &Scope) -> Option<SessionId> {
        match scope {
            Scope::SessionScope { session_id } => Some(*session_id),
            Scope::GlobalScope
            | Scope::UserScope { .. }
            | Scope::GroupScope { .. }
            | Scope::ProjectScope { .. }
            | Scope::ChannelScope { .. } => None,
        }
    }
}

/// A session lies in the project it names - a value of its document, since it is moved between
/// projects (issue 467).
impl LiesIn<Project> for Session {
    fn lying_in(project: &Project) -> Filter<SessionField> {
        Filter::in_project(project.id)
    }
}

/// The conditions a list of sessions is asked by.
impl Filter<SessionField> {
    /// The sessions `actor` takes part in (`Session::takes_part`).
    pub fn with_participant(actor: ActorId) -> Self {
        Filter::any(SessionField::Participants, Filter::eq(SessionField::Participant, actor))
    }

    /// The sessions whose results go to `project` (issue 467): those that lie in it.
    pub fn in_project(project: ProjectId) -> Self {
        Filter::eq(SessionField::Project, project)
    }
}

impl Secured for Session {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl SecuredMut for Session {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }
}

/// Sessions for the tests of this crate and of others, which write beside them only what they
/// differ in.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use crate::user::UserId;

    /// A session of `owner` named `name`, as a template builds one (`SessionTemplate::build`): read
    /// by its members (`Session::attributes_of`), the group of its participants (issue 23), whom
    /// the test sets. It lists one channel, `channel::testing::main_channel`. Its project is a
    /// stand-in: the kernel makes it one of its own when it stores it (issue 467).
    #[expect(
        clippy::expect_used,
        reason = "test code: a name that is none fails the test that gives it"
    )]
    pub fn make_session(name: &str, owner: UserId) -> Session {
        let id = SessionId::new();
        Session {
            name: Name::new(name).expect("a test's name of a session is one"),
            channels: vec![ChannelId::new()],
            security_attributes: Session::attributes_of(id, ActorId::User(owner), &[]),
            ..bare_session(id)
        }
    }

    /// A session of the system's that holds nothing but its id `session_id`: what `make_session` is
    /// made from, a test starts from whose session is nobody's, and a channel outside a running
    /// session belongs to (the kernel's `ChannelRuntime::outside_a_session`). It lists no channels
    /// and no participants, and its project is a stand-in.
    #[expect(clippy::expect_used, reason = "test code: the name is one")]
    pub fn bare_session(session_id: SessionId) -> Session {
        let now = Utc::now();
        Session {
            id: session_id,
            name: Name::new("s").expect("a name"),
            summary: None,
            briefing: None,
            language: None,
            time_zone: None,
            participants: Vec::new(),
            channels: Vec::new(),
            components: Default::default(),
            privacy: Default::default(),
            approval_rules: Vec::new(),
            workspace: None,
            project: ProjectId::new(),
            created_at: now,
            updated_at: now,
            security_attributes: SecurityAttributes::systems(),
            record: StoreRecord::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentId;
    use crate::group::Group;
    use crate::session::testing::bare_session;
    use crate::user::UserId;

    /// A new session of `owner` with `participants`, granting what `access` grants besides.
    fn session_of(owner: UserId, participants: Vec<Participant>, access: &[AclEntry]) -> Session {
        let id = SessionId::new();
        Session {
            participants,
            security_attributes: Session::attributes_of(id, ActorId::User(owner), access),
            ..bare_session(id)
        }
    }

    #[test]
    fn taking_a_user_in_uses_up_their_invitation_and_no_rule() {
        let alice = UserId::new();
        let bob = UserId::new();
        let carol = UserId::new();
        let access = [
            AclEntry { subject: Subject::Actor(ActorId::User(bob)), grant: Grant::Join },
            AclEntry { subject: Subject::Actor(ActorId::User(carol)), grant: Grant::Join },
            AclEntry { subject: Subject::Everyone, grant: Grant::Join },
        ];
        let mut session = session_of(alice, vec![Participant::User(alice)], &access);
        let id = session.id;
        assert!(session.take_in(Participant::User(bob)), "listed anew");
        assert!(!session.take_in(Participant::User(bob)), "listed already");
        assert!(session.take_in(Participant::Agent(AgentId::new())), "another listed anew");
        assert_eq!(session.participants.len(), 3, "each once");
        let joins: Vec<Subject> = session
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
            session.security_attributes.acl.contains(&AclEntry {
                subject: Subject::Group(GroupId::of_session(id)),
                grant: Grant::Read
            }),
            "read by its members"
        );
    }

    /// Issue 590: one let go is out of the participants and their group, their invitation used up
    /// all the same; a leave applied again changes nothing, and one taken in after it is listed
    /// again.
    #[test]
    fn one_let_go_is_out_of_the_session_and_a_leave_applied_again_changes_nothing() {
        let alice = UserId::new();
        let bob = UserId::new();
        let invitation = AclEntry::invitation(ActorId::User(bob));
        let mut session = session_of(alice, vec![Participant::User(alice)], &[invitation]);
        session.take_in(Participant::User(bob));

        let let_go = session.let_go(ActorId::User(bob)).as_ref().map(Participant::actor_id);
        assert_eq!(let_go, Some(ActorId::User(bob)), "let go");
        assert!(!session.takes_part(ActorId::User(bob)), "out of its participants");
        assert!(!Group::of_session(&session).has_member(ActorId::User(bob)), "and their group");
        assert!(!session.security_attributes.acl.contains(&invitation), "invitation used up");
        assert!(session.let_go(ActorId::User(bob)).is_none(), "nobody to let go again");

        let left = SessionUpdateEvent::ParticipantLeft(ActorId::User(bob));
        session.apply(&left).expect("a leave applied again");
        let listed: Vec<_> = session.participants.iter().map(Participant::actor_id).collect();
        assert_eq!(listed, [ActorId::User(alice)], "changes nothing");
        session.apply(&SessionUpdateEvent::ParticipantJoined(Participant::User(bob))).unwrap();
        assert!(session.takes_part(ActorId::User(bob)), "taken in after it, listed again");
    }

    /// Issue 590: undoing a taking-in sets back what it changed - out again, unless listed before,
    /// and the invitation given back -, and nothing for one let go meanwhile.
    #[test]
    fn undoing_a_taking_in_sets_back_the_participant_and_the_invitation() {
        let alice = UserId::new();
        let (bob, carol) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let invitation = AclEntry::invitation(bob);
        let before = session_of(alice, vec![Participant::User(alice)], &[invitation]);
        let mut session = before.clone();
        session.take_in(Participant::User(bob.as_user_id().unwrap()));

        assert!(session.undo_take_in(bob, &before), "taken out again");
        assert!(!session.takes_part(bob));
        assert!(session.security_attributes.acl.contains(&invitation), "invitation given back");
        assert!(!session.undo_take_in(carol, &before), "nobody to take out");
        // Let go between coming in and the undoing: who let him go decided.
        session.take_in(Participant::User(bob.as_user_id().unwrap()));
        session.let_go(bob);
        assert!(!session.undo_take_in(bob, &before), "let go already");
        assert!(!session.takes_part(bob), "and stays so");
        let mut listed = before.clone();
        listed.take_in(Participant::User(bob.as_user_id().unwrap()));
        let mut again = listed.clone();
        again.take_in(Participant::User(bob.as_user_id().unwrap()));
        assert!(!again.undo_take_in(bob, &listed), "listed before, so listed still");
        assert!(again.takes_part(bob));
    }

    /// The condition of the sessions an actor takes part in meets exactly
    /// those it is a participant of.
    #[test]
    fn the_sessions_with_a_participant_are_those_it_takes_part_in() {
        let alice = UserId::new();
        let agent = AgentId::new();
        let session =
            session_of(alice, vec![Participant::User(alice), Participant::Agent(agent)], &[]);
        let document = serde_json::to_value(&session).unwrap();
        for actor in [
            ActorId::User(alice),
            ActorId::Agent(agent),
            ActorId::User(UserId::new()),
            ActorId::Agent(AgentId::new()),
        ] {
            assert_eq!(
                Filter::with_participant(actor).matches(&document),
                session.takes_part(actor),
                "{actor}"
            );
        }
    }

    /// Issue 485: a session's new own project is its owner's and lies in its scope.
    #[test]
    fn a_new_own_project_is_the_owner_s_in_the_session_s_scope() {
        let alice = UserId::new();
        let session = session_of(alice, Vec::new(), &[]);
        let id = session.id;
        let own = session.new_own_project();
        assert_eq!(own.name, Project::own_name(id));
        assert_eq!(own.owner(), Some(alice));
        assert!(
            own.security_attributes.acl.contains(&AclEntry {
                subject: Subject::Group(GroupId::of_session(id)),
                grant: Grant::Read
            }),
            "read by its participants"
        );
    }

    /// Issue 639: the own project a session is made with is the one it names, and is read by the
    /// group of its members under that id, as every project is by its own.
    #[test]
    fn the_own_project_a_session_is_made_with_is_the_one_it_names() {
        let session = session_of(UserId::new(), Vec::new(), &[]);
        let own = session.own_project();
        assert_eq!(own.id, session.project, "the one it lies in");
        assert_eq!(own.name, Project::own_name(session.id));
        let members =
            AclEntry { subject: Subject::Group(GroupId::of_project(own.id)), grant: Grant::Read };
        assert!(own.security_attributes.acl.contains(&members), "read by its members");
    }

    /// Issue 467: the condition of the sessions of a project meets those
    /// whose results go to it, as it is changed.
    #[test]
    fn the_sessions_in_a_project_are_those_whose_results_go_to_it() {
        let mut session = session_of(UserId::new(), Vec::new(), &[]);
        let shared = ProjectId::new();
        assert!(!Filter::in_project(shared).matches(&serde_json::to_value(&session).unwrap()));
        session.apply(&SessionUpdateEvent::ProjectChanged(shared)).unwrap();
        assert_eq!(session.project, shared);
        assert!(Filter::in_project(shared).matches(&serde_json::to_value(&session).unwrap()));
    }

    #[test]
    fn a_change_is_made_into_the_session_s_values_or_leaves_it_as_it_was() {
        let alice = UserId::new();
        let mut session = session_of(alice, vec![Participant::User(alice)], &[]);
        session.rename(Name::new("planning").unwrap());
        session
            .apply(&SessionUpdateEvent::PurposeChanged {
                summary: Some("What we plan".to_string()),
                briefing: None,
            })
            .unwrap();
        session.apply(&SessionUpdateEvent::ParticipantJoined(Participant::User(alice))).unwrap();
        assert_eq!(
            (session.name.as_str(), session.summary.as_ref().map(|s| s.as_str())),
            ("planning", Some("What we plan"))
        );
        assert_eq!(session.participants.len(), 1, "taken in as `take_in` does: once");
        session.apply(&SessionUpdateEvent::LanguageChanged(Some("de".to_string()))).unwrap();
        assert_eq!(
            session.language.as_ref().map(Language::as_str),
            Some("de"),
            "made into a language"
        );
        assert!(
            session
                .apply(&SessionUpdateEvent::LanguageChanged(Some("no language".to_string())))
                .is_err(),
            "no language tag"
        );
        assert_eq!(session.language.as_ref().map(Language::as_str), Some("de"), "unchanged");
        session.apply(&SessionUpdateEvent::LanguageChanged(None)).unwrap();
        assert_eq!(session.language, None, "taken back");

        assert_eq!(session.effective_time_zone(), TimeZone::UTC, "UTC where it names none");
        session
            .apply(&SessionUpdateEvent::TimeZoneChanged(Some("Europe/Berlin".to_string())))
            .unwrap();
        assert_eq!(session.effective_time_zone().as_str(), "Europe/Berlin");
        assert!(
            session
                .apply(&SessionUpdateEvent::TimeZoneChanged(Some("Europe/Atlantis".to_string())))
                .is_err(),
            "no time zone"
        );
        assert_eq!(session.effective_time_zone().as_str(), "Europe/Berlin", "unchanged");
    }
}
