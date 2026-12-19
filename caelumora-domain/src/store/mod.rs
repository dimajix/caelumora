//! What the domain says of being stored.
//!
//! It holds:
//!
//! - what an entity is to be stored (`Stored`): its kind (`EntityKind`), what the store keeps of it
//!   (`StoreRecord`, its `Revision` among it), and the kind of its parent (`ParentKind`);
//! - what a state the stores keep tells of its changes (`Journaled`), and what it is to the state
//!   store (`state`);
//! - how a store fails (`StoreError`).
//!
//! What a query of a store asks is `query`'s, and what a page of a history is filtered by is
//! `history`'s. The stores themselves are `caelumora-store`'s.

pub mod state;
#[cfg(test)]
pub(crate) mod testing;

use crate::confidentiality::Classification;
use crate::event::EntityChange;
use crate::intern::intern;
use crate::query::Field;
use crate::removal::Removal;
use crate::security::{Refused, Secured, SecurityAttributes};
use crate::value::name::ScopedName;
use crate::value::ValueError;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::fmt::{Debug, Display};
use std::hash::{Hash, Hasher};
use std::ops::Not;
use std::str::FromStr;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found: {entity} {id}")]
    NotFound { entity: &'static str, id: String },
    /// An id that is taken - of an entity, or the name of a kind (issue
    /// 323).
    #[error("conflict: {0}")]
    Conflict(String),
    /// A name that another of the kind has in its name space (issue 250):
    /// creating, renaming or restoring one under it is refused.
    #[error("the name is taken by another {entity}")]
    NameTaken { entity: &'static str },
    #[error("validation: {0}")]
    Validation(String),
    /// A text that does not fit the field it was to be written into
    /// (issue 248): what the field is called and why.
    #[error("{0}")]
    Invalid(#[from] ValueError),
    /// A failure of what serves the store, or of how the server is composed, such as a scope whose
    /// holder no kind holds: nothing the caller asked for is wrong.
    #[error("backend: {0}")]
    Backend(String),
    /// What a store keeps that cannot be read as what it is to be - a state's document or journal,
    /// a chain's node or head (issue 659): the data is there, and broken, which asking again does
    /// not mend; unlike `Backend`, the store answered.
    #[error("unreadable: {what}")]
    Unreadable { what: String },
    /// Refused (issue 323): what was refused is its source.
    #[error("permission denied")]
    PermissionDenied(#[source] Refused),
    /// Written on a revision that is no longer the stored one (issue 492): something changed
    /// it meanwhile, or purged it. Whoever wrote reads it again and makes their change once
    /// more.
    #[error("the {entity} {id} was changed meanwhile")]
    Outdated { entity: &'static str, id: String },
}

impl StoreError {
    /// Whether it says that what was asked for is not there, or refused to the caller (`NotFound`,
    /// `PermissionDenied`), rather than that the store failed or the request did not fit.
    pub fn is_absent_or_refused(&self) -> bool {
        matches!(self, Self::NotFound { .. } | Self::PermissionDenied(_))
    }

    /// The id of the entity of kind `T` this error says is not there, or not the caller's to see;
    /// `None` for any other error, for one about another kind, and for one whose id is none of
    /// `T`'s - a lookup by name. What each kind's own error makes its `NotFound` of (issue 323).
    pub fn not_found<T: Stored>(&self) -> Option<T::Id> {
        match self {
            Self::NotFound { entity, id } if *entity == T::KIND.name() => id.parse().ok(),
            _ => None,
        }
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

/// What a lookup answers when what it looks for may no longer exist (issue 192), and what a write
/// answers when it may have been refused as outdated (issue 492).
pub trait StoreResultExt<T> {
    /// What was found, `None` if it is not there (`StoreError::NotFound`);
    /// any other error stays one.
    fn optional(self) -> StoreResult<Option<T>>;

    /// What a write answered, `None` if it was refused as outdated (`StoreError::Outdated`):
    /// whoever wrote reads again and makes the change once more. Any other error stays one.
    fn written(self) -> StoreResult<Option<T>>;

    /// What a creation answered, `None` if the id was taken (`StoreError::Conflict`) - made
    /// meanwhile elsewhere, or there before, deleted or not. Any other error stays one.
    fn created(self) -> StoreResult<Option<T>>;
}

impl<T> StoreResultExt<T> for StoreResult<T> {
    fn optional(self) -> StoreResult<Option<T>> {
        match self {
            Ok(found) => Ok(Some(found)),
            Err(StoreError::NotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn written(self) -> StoreResult<Option<T>> {
        match self {
            Ok(written) => Ok(Some(written)),
            Err(StoreError::Outdated { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn created(self) -> StoreResult<Option<T>> {
        match self {
            Ok(created) => Ok(Some(created)),
            Err(StoreError::Conflict(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// A state the `StateStore` keeps (issue 193): it tells what changed since
/// it was last stored, as a sequence of changes, so that a store writes only
/// that, and replays such changes onto what it stored before. A state is
/// small parts and growing ones - chains, values kept by digest - and its
/// `Change` has a variant per part: a growing part's records what was
/// added, a small part's its whole value, which `changes` puts at the end of
/// every sequence. Order holds within a part; across parts it is the fixed
/// order of `changes`, which loses nothing, since every reference between
/// parts is a digest or an id, resolved when read and never while replaying.
pub trait Journaled: Serialize + DeserializeOwned + Send {
    type Change: Serialize + DeserializeOwned + Send;
    /// What changed since `mark_stored`, in order.
    fn changes(&self) -> Vec<Self::Change>;
    /// Forgets the changes: they are stored.
    fn mark_stored(&mut self);
    /// Replays `change`, as a store does when loading what it appended -
    /// idempotent, and no change to store again (`Chain::apply`).
    ///
    /// # Errors
    /// If the change does not fit the state.
    fn apply(&mut self, change: Self::Change) -> Result<(), String>;
}

/// A kind of entity the stores keep: what the actions that concern every
/// kind alike are keyed by, and its name in errors. Open
/// (issue 323): each stored type names its own (`Stored::KIND`), so that a
/// kind is added without a change here. Its name is unique among the kinds;
/// it is also what the JSON store keeps the kind's files under, and what it is, and is equal, by.
/// Whether it is of configuration its constant says (`Stored::KIND`); a kind read back from its
/// name does not know it.
#[derive(Debug, Clone, Copy)]
pub struct EntityKind {
    name: &'static str,
    configuration: bool,
}

impl EntityKind {
    /// The kind of `name`, written in `snake_case`.
    pub const fn new(name: &'static str) -> Self {
        Self { name, configuration: false }
    }

    /// The kind of `name`, of configuration - personalities, templates, bundles, skills -, which
    /// may be the system's (issue 641).
    pub const fn configuration(name: &'static str) -> Self {
        Self { name, configuration: true }
    }

    /// Its name, as errors give it.
    pub fn name(self) -> &'static str {
        self.name
    }

    /// Whether it is a kind of configuration, which the system may own (issue 641).
    pub fn is_configuration(self) -> bool {
        self.configuration
    }
}

/// One kind by its name alone, whether it says it is of configuration or not.
impl PartialEq for EntityKind {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for EntityKind {}

impl Hash for EntityKind {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

/// Written as its name; read back as the kind of that name (`intern`), so
/// that an event from another instance (issue 122) names the kind this one
/// defines - or one nothing here waits for.
impl Serialize for EntityKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name)
    }
}

impl<'de> Deserialize<'de> for EntityKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|name| Self::new(intern(&name)))
    }
}

impl Display for EntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The revision of a stored entity (issue 492): counted up by every write of it, so that a write
/// made on an outdated one is refused (`StoreError::Outdated`) instead of overwriting what came
/// between - by every storage, in the step that writes, so that it holds against every writer of
/// the storage, also of another process. A new entity carries the first, which no stored one has:
/// it is created as the one after it (issue 500), so that a copy never stored is never taken for
/// one read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision(u64);

impl Revision {
    /// The revision after this one: what a write of an entity at this one is written as.
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }

    /// Its number: the first, that of an entity never stored, is 0.
    pub fn number(self) -> u64 {
        self.0
    }
}

/// What the store keeps of an entity beside its content (issues 164, 492): its revision, the mark
/// of its deletion and whether its purge has begun - one field of every kind (`Stored::record`),
/// flattened into its stored form, so that a new concern of the store changes this type and not
/// every kind. It travels with the entity through every read and write, as the revision check
/// needs; only the store changes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<Removal>,
    #[serde(default)]
    revision: Revision,
    #[serde(default, skip_serializing_if = "Not::not")]
    purging: bool,
}

impl StoreRecord {
    /// Whether, and by whom and when, it was deleted (issue 164).
    pub fn deleted(&self) -> Option<&Removal> {
        self.deleted.as_ref()
    }

    /// Marks it deleted, or with `None` takes the mark away.
    pub fn set_deleted(&mut self, deleted: Option<Removal>) {
        self.deleted = deleted;
    }

    /// Its revision (issue 492): as it was read, what a write of it is judged against - the first
    /// if it was never stored -; once the store wrote it, the one it was written as.
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Sets its revision: the store's, as it writes it.
    pub fn set_revision(&mut self, revision: Revision) {
        self.revision = revision;
    }

    /// Whether its purge has begun: what goes with it is being removed, and no restoring takes it
    /// back any more.
    ///
    /// It is begun only for what was deleted, which then stays deleted until it is purged.
    pub fn purging(&self) -> bool {
        self.purging
    }

    /// Marks its purge begun: the store's, as it begins it (`EntityStore::begin_purge`).
    pub fn begin_purge(&mut self) {
        self.purging = true;
    }
}

/// An entity the `EntityStore` keeps: what the stores are generic over, besides `Secured`. Every
/// kind is marked when it is deleted, not removed (issue 164): what holds content, an identity, or
/// a definition that is managed. A store keeps it as it is serialized, and hands out copies, so
/// that a backend can keep any kind (issue 323). Every kind carries what the store keeps of it in
/// one field (`StoreRecord`) - its revision (issue 492), by which a write of it is judged, among
/// it.
pub trait Stored: Secured + Clone + Serialize + DeserializeOwned + Send + Sync + 'static {
    /// Its kind (issue 323), by which what is done with it is asked and
    /// named.
    const KIND: EntityKind;

    /// What it is kept and found by: a UUID under a type of its kind's
    /// (`define_id!`), so that every store keys every kind alike.
    type Id: Clone
        + Eq
        + Hash
        + Display
        + FromStr
        + Debug
        + Send
        + Sync
        + From<Uuid>
        + Into<Uuid>
        + 'static;

    /// The kind of its parent, the entity whose id its address names before its own, such as a
    /// channel's `Session`; `NoEntity` for a kind that has none.
    ///
    /// Its events name the parent beside its own id.
    type Parent: ParentKind;

    /// The fields a query of its kind names (issue 293).
    type Field: Field;

    /// Its id.
    fn id(&self) -> Self::Id;

    /// Its address, as its events name it: its id, or its parent's id and its own, such as a
    /// channel's `(SessionId, ChannelId)`.
    fn address(&self) -> Address<Self>;

    /// Its name and the scope it lies in, if its kind is `Scoped` - a name
    /// unique of its kind in that scope, which the store keeps so (issue
    /// 250) -; `None` for a kind without one.
    fn unique_name(&self) -> Option<ScopedName> {
        None
    }

    /// What the store keeps of it beside its content: its revision, the mark of its deletion and
    /// whether its purge has begun.
    fn record(&self) -> &StoreRecord;

    /// The same, for the store to change as it writes.
    fn record_mut(&mut self) -> &mut StoreRecord;

    /// Notes that it was changed `at`, for a kind that keeps when it was changed last; nothing for
    /// one that does not. The store's, as it writes a change (`EntityStore::update`).
    fn touch(&mut self, _at: DateTime<Utc>) {}

    /// Nothing if it may be stored as it is; why not otherwise, which the
    /// store answers as `StoreError::Validation` when it is created or
    /// changed.
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }

    /// How it is classified - a channel, a workspace, a skill, an artifact -,
    /// `None` for a kind that is not. Whoever reaches it through the store
    /// must be cleared for it (issue 322).
    fn classification(&self) -> Option<&Classification> {
        None
    }

    /// The part of it whose readers alone are to hear of `change` - for a new artifact its first
    /// version, for a version published that version (issue 316) -: read apart from it, as a file
    /// in its directory, so that what is announced of it reaches who reads both. `None` where
    /// whoever reads it hears of the change, the default.
    fn part_announced(&self, _change: &EntityChange) -> Option<SecurityAttributes> {
        None
    }
}

/// A kind whose changes are told by an update event (issues 248, 358): the
/// event says what was asked, `apply` makes it into the kind's values - where
/// it was asked and wherever it is announced, so that every live copy changes
/// alike.
pub trait Updatable: Stored {
    /// What a change of it says, as it is asked and announced
    /// (`GlobalEvent::updated`).
    type Update: Serialize + DeserializeOwned + Send + Sync;

    /// Applies `update`: what it says is made into its values here.
    ///
    /// # Errors
    /// `ValueError` if what it says does not fit; it is then unchanged.
    fn apply(&mut self, update: &Self::Update) -> Result<(), ValueError>;
}

/// The kind of an entity's parent: a stored kind, or `NoEntity`.
///
/// It says how an entity with an id `I` is named, its `Address`, and how its events write that.
pub trait ParentKind {
    /// How an entity with the id `I` is named: by its parent's id and its own, or by its own alone
    /// where it has no parent.
    type Address<I>;

    /// `address` as an event writes it: the parent's id, if any, and its own.
    fn write<I: Display>(address: &Self::Address<I>) -> (Option<String>, String);

    /// The address an event wrote as `parent` and `id`.
    ///
    /// `None` if one of them is no id of its kind, or if it names a parent the kind has not.
    fn read<I: FromStr>(parent: Option<&str>, id: &str) -> Option<Self::Address<I>>;
}

/// A parent of a stored kind: an entity is named by its parent's id and its own.
impl<T: Stored> ParentKind for T {
    type Address<I> = (T::Id, I);

    fn write<I: Display>((parent, id): &(T::Id, I)) -> (Option<String>, String) {
        (Some(parent.to_string()), id.to_string())
    }

    fn read<I: FromStr>(parent: Option<&str>, id: &str) -> Option<(T::Id, I)> {
        Some((parent?.parse().ok()?, id.parse().ok()?))
    }
}

/// What a kind without a parent names as its `Stored::Parent`, such as a session, an agent or a
/// user. There is none of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoEntity {}

/// No parent: an entity is named by its own id alone.
impl ParentKind for NoEntity {
    type Address<I> = I;

    fn write<I: Display>(id: &I) -> (Option<String>, String) {
        (None, id.to_string())
    }

    fn read<I: FromStr>(parent: Option<&str>, id: &str) -> Option<I> {
        match parent {
            None => id.parse().ok(),
            Some(_) => None,
        }
    }
}

/// How an entity of the kind `T` is named: its id, or its parent's id and its own, such as a
/// channel's `(SessionId, ChannelId)`.
pub type Address<T> = <<T as Stored>::Parent as ParentKind>::Address<<T as Stored>::Id>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::ActorId;
    use crate::agent::testing::make_personality;
    use crate::channel::testing::make_channel;
    use crate::group::Group;
    use crate::scope::Scope;
    use crate::session::testing::bare_session;
    use crate::session::{Session, SessionId};
    use crate::template::testing::make_template;
    use crate::user::testing::make_user;
    use crate::user::UserId;
    use crate::value::name::ScopedName;
    use serde_json::{json, Value};

    /// What the store keeps of an entity is stored as three fields of its own: the revision
    /// always, the mark and the purge only once they are set.
    #[test]
    fn a_record_is_stored_as_three_fields() {
        let fresh = StoreRecord::default();
        assert_eq!(serde_json::to_value(&fresh).unwrap(), json!({ "revision": 0 }));
        let mut purged = StoreRecord::default();
        let removal = Removal::now(ActorId::System);
        purged.set_deleted(Some(removal.clone()));
        purged.set_revision(Revision::default().next());
        purged.begin_purge();
        let stored = serde_json::to_value(&purged).unwrap();
        let expected = json!({ "deleted": removal, "revision": 1, "purging": true });
        assert_eq!(stored, expected);
        assert_eq!(serde_json::from_value::<StoreRecord>(stored).unwrap(), purged);
        assert_eq!(serde_json::from_value::<StoreRecord>(json!({})).unwrap(), fresh);
    }

    /// Every kind stores its record flattened among its own fields, not as a field of its own.
    #[test]
    fn a_kind_stores_its_record_among_its_fields() {
        fn flattened<T: Stored>(value: &T) {
            let stored: Value = serde_json::to_value(value).unwrap();
            assert!(stored.get("revision").is_some(), "a {} stores its revision", T::KIND);
            assert!(stored.get("record").is_none(), "a {} keeps no record apart", T::KIND);
        }
        let session = SessionId::new();
        flattened(&bare_session(session));
        flattened(&make_channel(session, "general"));
        flattened(&make_template("research"));
        flattened(&make_personality("analyst"));
        flattened(&make_user("alice"));
        let name = ScopedName::new("friends", Scope::GlobalScope).unwrap();
        flattened(&Group::team(name, ActorId::User(UserId::new())));
    }

    /// A kind's own error tells by the store's which of its entities is not there - only one of
    /// its kind, by an id of its kind.
    #[test]
    fn what_is_not_found_is_told_by_its_kind_and_id() {
        let session = SessionId::new();
        let gone = StoreError::NotFound { entity: Session::KIND.name(), id: session.to_string() };
        assert_eq!(gone.not_found::<Session>(), Some(session));
        assert_eq!(gone.not_found::<Group>(), None, "not of another kind");
        let unreadable = StoreError::NotFound { entity: Session::KIND.name(), id: "x".to_string() };
        assert_eq!(unreadable.not_found::<Session>(), None, "nor by what is no id of it");
        assert_eq!(StoreError::Backend("disk".to_string()).not_found::<Session>(), None);
    }

    #[test]
    fn what_is_not_found_is_none_and_every_other_error_stays_one() {
        let found: StoreResult<u32> = Ok(1);
        assert_eq!(found.optional().unwrap(), Some(1));
        let gone: StoreResult<u32> =
            Err(StoreError::NotFound { entity: "user", id: "1".to_string() });
        assert_eq!(gone.optional().unwrap(), None);
        let failed: StoreResult<u32> = Err(StoreError::Backend("disk".to_string()));
        assert!(matches!(failed.optional(), Err(StoreError::Backend(_))));
    }
}
