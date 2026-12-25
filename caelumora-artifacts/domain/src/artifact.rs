//! An artifact (issue 271): a result an agent published, kept as fixed versions beyond the
//! workspace it was copied from. It belongs to the user the agent acts for and lies in the scope of
//! the project its session's results go to (issue 467), as long as the project: a session's own
//! goes with the session, a shared one outlives it. One classification holds for all its versions:
//! the one its first version was published with. Its content lies in the storage the artifact
//! names, configured, not stored, one piece per version; the document holds what is known of them.

use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::ContentId;
use caelumora_domain::define_id;
use caelumora_domain::digest::Digest;
use caelumora_domain::event::EntityChange;
use caelumora_domain::project::ProjectId;
use caelumora_domain::query::Field;
use caelumora_domain::scope::{Scope, Scoped, ScopedField};
use caelumora_domain::security::{
    AclEntry, Grant, Secured, SecuredMut, SecurityAttributes, Subject,
};
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::AccessSnapshot;
use caelumora_domain::store::{EntityKind, NoEntity, StoreRecord, Stored};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::{Described, Description};
use caelumora_domain::value::ValueError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::iter;

define_id!(ArtifactId);

/// A change of an artifact of its own kind: a version after the first, which makes it. What every
/// kind keeps alike - its description, its access list - is announced as a change of its own
/// (`EntityChange`, issue 638).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ArtifactUpdateEvent {
    /// A version after the first was published.
    VersionPublished(u32),
}

/// What an artifact's new access list hands on to its versions (issue 316).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionAccess {
    /// Whom the list newly names reads every version there is as well, as `setfacl -R` hands an
    /// entry to a directory's files.
    Handed,
    /// The lists of its versions stay as they are.
    Kept,
}

/// What a query of artifacts may name (issue 293), each where it lies in
/// an artifact as it is stored. Those of a version lie within an element of
/// `Versions`, those of an entry within an element of `Acl` or `VersionAcl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactField {
    /// Where it lies: a `Scope`.
    Scope,
    /// Who owns it: an `ActorId`.
    Owner,
    /// Its own access list: entries.
    Acl,
    /// Its versions.
    Versions,
    /// Of a version: the session it was published in.
    VersionSession,
    /// Of a version: the channel it was published in.
    VersionChannel,
    /// Of a version: its own access list - entries.
    VersionAcl,
    /// Of an entry of an access list: whom it names, a `Subject`.
    Subject,
}

impl ScopedField for ArtifactField {
    const SCOPE: Self = ArtifactField::Scope;
}

impl Field for ArtifactField {
    fn path(self) -> &'static [&'static str] {
        match self {
            ArtifactField::Scope => &["scope"],
            ArtifactField::Owner => &["security_attributes", "owner_id"],
            ArtifactField::Acl => &["security_attributes", "acl"],
            ArtifactField::Versions => &["versions"],
            ArtifactField::VersionSession => &["session_id"],
            ArtifactField::VersionChannel => &["channel_id"],
            ArtifactField::VersionAcl => &["acl"],
            ArtifactField::Subject => &["subject"],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: ArtifactId,
    /// What it is found by and where it lies: a file name, unique in its project (issue 250), in
    /// the project's scope (issue 467), fixed when the artifact is made: its content lies under
    /// its project. The project says how long it is kept, not whose it is: it is its owner's.
    #[serde(flatten)]
    pub name: ScopedName,
    /// The name of the storage its content lies in, as the configuration
    /// names it; fixed when the artifact is made.
    pub storage: String,
    /// What it is as a whole, as its owner describes it; `None` if they did
    /// not. What a publication says goes to its version (issue 23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    /// How every version is classified: the workspace's its first version
    /// was copied from, fixed.
    pub classification: Classification,
    /// Its versions, oldest first, numbered from 1 without gaps; never
    /// empty, and none removed but with the artifact.
    pub versions: Vec<ArtifactVersion>,
    /// Owned by the user the publishing agent acts for. Its list grants
    /// reading and adding to the artifact (issue 316): the participants of
    /// every channel a version was published in, and whom its owner shares
    /// it with. Reading a version needs the version's list besides.
    pub security_attributes: SecurityAttributes,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

/// One version of an artifact: what was published, where and by whom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactVersion {
    /// 1 for the first, one more for each later one: given as the document is written
    /// (`Artifact::add_version`).
    pub number: u32,
    /// Where its content lies in the artifact's storage: under a key of this publication's own
    /// (`artifacts/<project>/<artifact>/<content>`, issue 492), as an attachment lies under its
    /// `ContentId`.
    pub content: ContentId,
    pub size: u64,
    /// The digest of its content (`digest::content`).
    pub digest: Digest,
    /// What its producer said it is; `None` where it said nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// What it is, as it was described when it was published; `None` if
    /// nobody said. The version's own, so that what was said of a draft
    /// reaches nobody who reads a later version alone (issue 23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<Description>,
    /// The channel it was published in.
    pub session_id: SessionId,
    pub channel_id: ChannelId,
    /// The agent that published it.
    pub published_by: ActorId,
    pub published_at: DateTime<Utc>,
    /// Who reads this version, of those who read the artifact (issues 23,
    /// 316): reading it needs both lists, as a file in HDFS needs its
    /// directory's. As it is published, the participants of the channel it was
    /// published in. Grants reading alone; the artifact's owner and its list
    /// are the artifact's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acl: Vec<AclEntry>,
}

impl Artifact {
    /// A new artifact `id` of `owner`, of `name` where it lies, in `storage`, classified
    /// `classification`, with its first version `first`, added as `add_version` adds one. The id
    /// is given, since its content is stored by it before the document is.
    pub fn new(
        id: ArtifactId,
        name: ScopedName,
        storage: impl Into<String>,
        classification: Classification,
        owner: ActorId,
        first: ArtifactVersion,
    ) -> Self {
        let now = Utc::now();
        let mut artifact = Self {
            id,
            name,
            storage: storage.into(),
            description: None,
            classification,
            versions: Vec::new(),
            security_attributes: SecurityAttributes::owned_by(owner),
            created_at: now,
            updated_at: now,
            record: StoreRecord::default(),
        };
        artifact.add_version(first);
        artifact
    }

    /// The project it lies in (issue 467); `None` only for a document that could not be stored
    /// (`Stored::validate`).
    pub fn project(&self) -> Option<ProjectId> {
        self.name.scope.project()
    }

    /// Its version `number`, if it has one.
    pub fn version(&self, number: u32) -> Option<&ArtifactVersion> {
        self.versions.iter().find(|v| v.number == number)
    }

    /// Its latest version; `None` only for a document that could not be
    /// stored.
    pub fn latest(&self) -> Option<&ArtifactVersion> {
        self.versions.last()
    }

    /// Who reads version `version` of those who read the artifact (issue
    /// 316): its owner, and whom the version's own list grants it - as
    /// attributes a policy decides by. Reading the version needs the
    /// artifact's attributes to grant it as well.
    pub fn version_attributes(&self, version: &ArtifactVersion) -> SecurityAttributes {
        SecurityAttributes { owner_id: self.security_attributes.owner_id, acl: version.acl.clone() }
    }

    /// Lets `subject` read the artifact, unless its list grants it already
    /// (issue 316): whoever is to read a version has to read the artifact.
    pub fn grant_reading(&mut self, subject: Subject) {
        grant_reading(&mut self.security_attributes.acl, subject);
    }

    /// Gives it the access list `acl`, whom the list newly names reading every version there is
    /// as well if `versions` says `Handed` (`setfacl -R`, issue 339) - reading, whatever `acl`
    /// grants of the artifact. Whom the list no longer names reads no version, since that needs
    /// the artifact's list too.
    pub fn set_acl(&mut self, acl: &[AclEntry], versions: VersionAccess) {
        if versions == VersionAccess::Handed {
            let had = &self.security_attributes.acl;
            let named: Vec<Subject> = acl
                .iter()
                .map(|entry| entry.subject)
                .filter(|subject| !had.iter().any(|entry| entry.subject == *subject))
                .collect();
            for version in &mut self.versions {
                for subject in &named {
                    version.grant_reading(*subject);
                }
            }
        }
        self.security_attributes.acl = acl.to_vec();
    }

    /// Adds `version` as its next one, numbered after the latest, and answers its number; whom the
    /// version's list names reads the artifact (`grant_reading`).
    pub fn add_version(&mut self, mut version: ArtifactVersion) -> u32 {
        for entry in &version.acl {
            self.grant_reading(entry.subject);
        }
        version.number = self.latest().map_or(1, |latest| latest.number + 1);
        let number = version.number;
        self.versions.push(version);
        number
    }
}

impl Stored for Artifact {
    const KIND: EntityKind = EntityKind::new("artifact");
    type Id = ArtifactId;
    type Parent = NoEntity;
    type Field = ArtifactField;

    fn id(&self) -> ArtifactId {
        self.id
    }

    fn address(&self) -> ArtifactId {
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

    /// An artifact lies in a project's scope (issue 467) - whose it is, is the policy's to say
    /// (`AccessPolicy::owner_of_new`, issue 641) -, and has its versions
    /// numbered from 1 without gaps; a version's list names whom an artifact's may (issue 23) and
    /// grants reading alone - reading the version, of those who read the artifact (issue 316).
    fn validate(&self) -> Result<(), String> {
        if !matches!(self.name.scope, Scope::ProjectScope { .. }) {
            return Err("an artifact lies in a project's scope".to_string());
        }
        for version in &self.versions {
            self.version_attributes(version).validate()?;
            if version.acl.iter().any(|entry| entry.grant != Grant::Read) {
                return Err(
                    "a version's list grants reading alone; changing is the artifact's to grant"
                        .to_string(),
                );
            }
        }
        if self.versions.is_empty() {
            return Err("an artifact has at least one version".to_string());
        }
        if self.versions.iter().zip(1..).any(|(version, number)| version.number != number) {
            return Err("an artifact's versions are numbered from 1 without gaps".to_string());
        }
        Ok(())
    }

    fn classification(&self) -> Option<&Classification> {
        Some(&self.classification)
    }

    /// The version a change concerns (issue 316): made, its first - an artifact is made with it -;
    /// a version published, that one. Whoever is to hear of it reads that version as well. A
    /// version it does not have concerns nothing - which no artifact stored lacks, its versions
    /// kept and numbered from 1 without gaps (`validate`).
    fn part_announced(&self, change: &EntityChange) -> Option<SecurityAttributes> {
        let number = match change {
            EntityChange::Created => 1,
            _ => match change.update()? {
                ArtifactUpdateEvent::VersionPublished(number) => number,
            },
        };
        self.version(number).map(|version| self.version_attributes(version))
    }
}

impl ArtifactVersion {
    /// Lets `subject` read this version, unless its list grants it already.
    pub fn grant_reading(&mut self, subject: Subject) {
        grant_reading(&mut self.acl, subject);
    }
}

/// Adds reading by `subject` to `acl`, unless an entry grants it already.
fn grant_reading(acl: &mut Vec<AclEntry>, subject: Subject) {
    if !acl.iter().any(|entry| entry.subject == subject) {
        acl.push(AclEntry { subject, grant: Grant::Read });
    }
}

impl Secured for Artifact {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }

    /// Its access list and those of its versions (issue 316).
    fn access_lists(&self) -> impl Iterator<Item = &[AclEntry]> {
        iter::once(self.security_attributes.acl.as_slice())
            .chain(self.versions.iter().map(|version| version.acl.as_slice()))
    }
}

impl SecuredMut for Artifact {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }

    /// Its access list and those of its versions (issue 316).
    fn access_lists_mut(&mut self) -> impl Iterator<Item = &mut Vec<AclEntry>> {
        iter::once(&mut self.security_attributes.acl)
            .chain(self.versions.iter_mut().map(|version| &mut version.acl))
    }
}

impl Described for Artifact {
    fn describe(&mut self, description: Option<Description>) -> Result<(), ValueError> {
        self.description = description;
        Ok(())
    }
}

impl Scoped for Artifact {
    fn scoped_name(&self) -> ScopedName {
        self.name.clone()
    }
}

/// An artifact as the viewer sees it (issue 271): its owner, among their
/// artifacts - with every version -, or a reader of a channel - with the
/// versions published there alone.
#[derive(Debug, Clone)]
pub struct ArtifactSnapshot {
    /// With the versions the viewer may read alone (issue 23).
    pub artifact: Artifact,
    /// Whether the viewer may change it - describe it, share it, delete it (`UpdateArtifact`): its
    /// owner.
    pub can_change: bool,
    /// Whether the viewer may add a version (`WriteArtifact`, issue 23).
    pub can_write: bool,
    /// Its own access list, for whoever may change it - empty for
    /// everybody else.
    pub access: Vec<AccessSnapshot>,
    /// The lists of its versions, by number, for whoever may change it.
    pub version_access: BTreeMap<u32, Vec<AccessSnapshot>>,
    /// Where its versions were published, by number (issue 291) - asked
    /// for where one artifact is read
    /// (`ArtifactView::snapshot_with_publications`): those whose channel the
    /// viewer may read alone.
    pub publications: BTreeMap<u32, PublicationSnapshot>,
}

/// Where a version of an artifact was published and by whom, by name (issue
/// 291), as a reader of its channel knows them.
#[derive(Debug, Clone, PartialEq)]
pub struct PublicationSnapshot {
    pub session_name: String,
    pub channel_name: String,
    /// `None` for a publisher that no longer exists.
    pub published_by: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::digest;
    use caelumora_domain::event::GlobalEvent;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_security::{OwnershipPolicy, Policies, SecurityContext};
    use caelumora_store::Persistence;
    use std::sync::Arc;

    /// A version of `content`, published in a channel of `session_id`.
    fn version(content: &[u8], session_id: SessionId) -> ArtifactVersion {
        ArtifactVersion {
            number: 0,
            content: ContentId::new(),
            size: content.len() as u64,
            digest: digest::content(content),
            media_type: None,
            description: None,
            session_id,
            channel_id: ChannelId::new(),
            published_by: ActorId::User(UserId::new()),
            published_at: Utc::now(),
            acl: Vec::new(),
        }
    }

    fn artifact(scope: Scope, owner: UserId) -> Artifact {
        Artifact::new(
            ArtifactId::new(),
            ScopedName::new("report.csv", scope).unwrap(),
            "files",
            Classification::CHANNEL_DEFAULT,
            ActorId::User(owner),
            version(b"a,b", SessionId::new()),
        )
    }

    /// Issue 467: an artifact lies in a project's scope and nowhere else - whose it is, is the
    /// policy's to say (issue 641).
    #[test]
    fn an_artifact_lies_in_a_project_and_nowhere_else() {
        let alice = UserId::new();
        let session_id = SessionId::new();
        let project_id = ProjectId::new();
        let project = Scope::ProjectScope { project_id };
        assert!(artifact(project.clone(), alice).validate().is_ok());
        assert_eq!(
            artifact(project.clone(), alice).project(),
            Some(project_id),
            "the project it lies in"
        );
        for scope in [
            Scope::SessionScope { session_id },
            Scope::UserScope { user_id: alice },
            Scope::GlobalScope,
            Scope::ChannelScope { session_id, channel_id: ChannelId::new() },
        ] {
            assert!(artifact(scope.clone(), alice).validate().is_err(), "not in {scope:?}");
        }
    }

    /// Issue 316: an artifact made concerns its first version, a version published that version,
    /// whose readers alone are to hear of it; any other change concerns the artifact alone.
    #[test]
    fn a_change_concerns_the_version_it_made_or_published() {
        let mut artifact =
            artifact(Scope::ProjectScope { project_id: ProjectId::new() }, UserId::new());
        let mut second = version(b"a,b\n1,2", SessionId::new());
        second.grant_reading(Subject::Group(GroupId::of_channel(second.channel_id)));
        let number = artifact.add_version(second);
        let of = |number| artifact.version(number).map(|v| artifact.version_attributes(v));
        let published = GlobalEvent::updated::<Artifact>(
            &artifact.id,
            &ArtifactUpdateEvent::VersionPublished(number),
        );

        assert_eq!(artifact.part_announced(&EntityChange::Created), of(1), "made with the first");
        assert_eq!(artifact.part_announced(&published.change), of(number), "the one published");
        assert_ne!(of(1), of(number), "read by others");
        for change in [EntityChange::Deleted, EntityChange::AccessChanged] {
            assert_eq!(artifact.part_announced(&change), None, "{change:?}: the artifact's");
        }
    }

    /// Issue 316: a new access list hands whom it newly names every version, if it is to - not
    /// whom the artifact's list named already, whose reading of a version stays its own.
    #[test]
    fn a_new_access_list_hands_on_whom_it_newly_names() {
        let mut artifact =
            artifact(Scope::ProjectScope { project_id: ProjectId::new() }, UserId::new());
        artifact.add_version(version(b"a,b\n1,2", SessionId::new()));
        let team = Subject::Group(GroupId::new());
        let bob = Subject::Actor(ActorId::User(UserId::new()));
        artifact.grant_reading(team);
        let acl = [
            AclEntry { subject: team, grant: Grant::Read },
            AclEntry { subject: bob, grant: Grant::Write },
        ];
        let readers = |artifact: &Artifact| -> Vec<Vec<Subject>> {
            let subjects = |v: &ArtifactVersion| v.acl.iter().map(|entry| entry.subject).collect();
            artifact.versions.iter().map(subjects).collect()
        };

        let mut kept = artifact.clone();
        kept.set_acl(&acl, VersionAccess::Kept);
        assert_eq!(readers(&kept), [vec![], vec![]], "the versions' lists as they were");
        assert_eq!(kept.security_attributes.acl, acl, "the artifact's list given");
        artifact.set_acl(&acl, VersionAccess::Handed);
        assert_eq!(artifact.security_attributes.acl, acl, "alike");
        assert_eq!(readers(&artifact), [vec![bob], vec![bob]], "bob alone, newly named");
        assert!(
            artifact.versions.iter().flat_map(|v| &v.acl).all(|entry| entry.grant == Grant::Read),
            "reading a version, whatever the list grants of the artifact"
        );
    }

    #[test]
    fn versions_are_numbered_from_one_and_kept() {
        let session_id = SessionId::new();
        let mut kept =
            artifact(Scope::ProjectScope { project_id: ProjectId::new() }, UserId::new());
        assert_eq!(kept.latest().map(|v| v.number), Some(1));
        assert_eq!(kept.add_version(version(b"a,b\n1,2", session_id)), 2);
        assert_eq!(
            (kept.version(1).map(|v| v.size), kept.version(2).map(|v| v.size)),
            (Some(3), Some(7))
        );
        assert!(kept.validate().is_ok());

        let gapped = Artifact { versions: vec![kept.versions[1].clone()], ..kept.clone() };
        assert!(gapped.validate().is_err(), "not from 2");
        let empty = Artifact { versions: vec![], ..kept };
        assert!(empty.validate().is_err(), "not without one");
    }

    #[test]
    fn a_version_is_read_by_whom_its_own_list_grants_it_of_the_artifacts_readers() {
        let (alice, bob) = (UserId::new(), UserId::new());
        let session_id = SessionId::new();
        let drafts = GroupId::of_channel(ChannelId::new());
        let team = GroupId::of_channel(ChannelId::new());
        let read_by = |group| AclEntry { subject: Subject::Group(group), grant: Grant::Read };
        let mut shared = artifact(Scope::ProjectScope { project_id: ProjectId::new() }, alice);
        shared.versions[0].acl = vec![read_by(drafts)];
        shared.add_version(ArtifactVersion {
            acl: vec![read_by(team)],
            ..version(b"final", session_id)
        });
        shared.security_attributes = shared
            .security_attributes
            .clone()
            .granting(Subject::Actor(ActorId::User(bob)), Grant::Read);
        let bobs = AclEntry { subject: Subject::Actor(ActorId::User(bob)), grant: Grant::Read };
        assert_eq!(
            shared.version_attributes(&shared.versions[0]).acl,
            [read_by(drafts)],
            "the draft: its own list"
        );
        assert_eq!(
            shared.version_attributes(&shared.versions[1]).acl,
            [read_by(team)],
            "the final one: not the drafts' readers, nor the artifact's"
        );
        assert_eq!(
            shared.version_attributes(&shared.versions[1]).owner_id,
            ActorId::User(alice),
            "its owner, the artifact's"
        );
        assert_eq!(
            shared.security_attributes.acl,
            [read_by(team), bobs],
            "who reads the version added reads the artifact; its list is its own besides"
        );
        shared.grant_reading(Subject::Actor(ActorId::User(bob)));
        shared.grant_reading(Subject::Group(drafts));
        assert_eq!(
            shared.security_attributes.acl,
            [read_by(team), bobs, read_by(drafts)],
            "reading granted once, where it was not"
        );
        assert!(shared.validate().is_ok());
        let mut written = shared.clone();
        written.versions[1].acl = vec![AclEntry { grant: Grant::Write, ..read_by(team) }];
        assert!(written.validate().is_err(), "a version's list grants reading alone");
        let lists: Vec<&[AclEntry]> = shared.access_lists().collect();
        let own = shared.security_attributes.acl.as_slice();
        assert_eq!(
            lists,
            [own, shared.versions[0].acl.as_slice(), shared.versions[1].acl.as_slice()],
            "its own, then its versions': whose entries the store asks the policy of (issue 641)"
        );
    }

    /// The store asks whom an entry may grant a right of a version's list too: a version's list
    /// that names an agent is refused as the artifact's own would be.
    #[tokio::test]
    async fn the_store_refuses_a_version_that_names_an_agent() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let store = Persistence::in_memory(policies).entity_store::<Artifact>().unwrap();
        let mut made =
            artifact(Scope::ProjectScope { project_id: ProjectId::new() }, UserId::new());
        let agents = Subject::Actor(ActorId::Agent(AgentId::new()));
        made.versions[0].acl = vec![AclEntry { subject: agents, grant: Grant::Read }];
        let refused = store.create(&SecurityContext::system(), &mut made).await;
        assert!(matches!(refused, Err(StoreError::Validation(_))), "{refused:?}");
    }

    #[test]
    fn an_artifact_is_written_without_what_it_does_not_have() {
        let made = artifact(Scope::ProjectScope { project_id: ProjectId::new() }, UserId::new());
        let written = serde_json::to_value(&made).unwrap();
        assert!(
            written.get("description").is_none() && written.get("deleted").is_none(),
            "{written}"
        );
        assert!(written["versions"][0].get("media_type").is_none());
        let read: Artifact = serde_json::from_value(written).unwrap();
        assert_eq!((read.id, read.name, read.versions), (made.id, made.name, made.versions));
    }
}
