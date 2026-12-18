//! The behaviour every store implementation owes (issue 93): one suite that
//! every backend runs - the `MemoryStore` here, the `JsonFileStore` in
//! `caelumora-store-json` (issue 446), with the feature `test-support` -, so
//! that they can't drift apart. What is specific to one store - files on
//! disk, concurrent writers - stays in that store's own tests.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use crate::documents;
use crate::history::{Histories, HistoryStore};
use crate::memberships::StoreMemberships;
use crate::transcript::{TranscriptStore, Transcripts};
use crate::{EntityStore, EntityStores, PersistenceBackend, Presence, StateStore};
use caelumora_domain::actor::testing::context_in;
use caelumora_domain::actor::ActorId;
use caelumora_domain::actor::{ActorEvent, Envelope, EventContext};
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::{Agent, AgentChannelState, AgentId, Personality, PersonalityId};
use caelumora_domain::approval::Approval;
use caelumora_domain::chain::{HeldFrom, Node, Position};
use caelumora_domain::channel::testing::make_channel;
use caelumora_domain::channel::{
    moderation_components, Channel, ChannelId, ChannelState, ThreadId, ThreadOrigin,
};
use caelumora_domain::component::{
    ComponentBundle, ComponentBundleId, ComponentConfig, ComponentDescriptor,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{PromptAt, PromptRef};
use caelumora_domain::course::testing::in_tools;
use caelumora_domain::course::Course;
use caelumora_domain::define_id;
use caelumora_domain::digest;
use caelumora_domain::digest::Digest;
use caelumora_domain::external_agent::ConversationId;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::history::testing::items_of;
use caelumora_domain::history::{
    Attended, Audience, History, HistoryFold, HistoryPage, Reader, Recorded, Takes, EVERY_POSITION,
};
use caelumora_domain::kept::{Kept, KeptKind};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::CallVisibility;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::query::{Field, Filter, Page, Query};
use caelumora_domain::removal::{Removal, RemovalId};
use caelumora_domain::role::RoleId;
use caelumora_domain::scope::{Scope, Scoped};
use caelumora_domain::security::{AclEntry, Grant, Secured, SecurityAttributes, Subject};
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::state::{Part, PartKey, State, StateKind};
use caelumora_domain::store::{
    EntityKind, Journaled, NoEntity, Revision, StoreError, StoreRecord, StoreResult, Stored,
};
use caelumora_domain::template::testing::{make_channel_template, make_template};
use caelumora_domain::template::{ChannelTemplate, SessionTemplate, SessionTemplateId};
use caelumora_domain::tool::testing::{make_running_call, make_tool_call};
use caelumora_domain::tool::{ToolCall, ToolCallState, ToolSet};
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::TurnState;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::{ReadMark, User, UserChannelState, UserId, UserProfile};
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_domain::value::text::Introduction;
use caelumora_domain::work::TurnId;
use caelumora_domain::work::Work;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_security::{AccessPolicy, ActionType, OwnershipPolicy, SecurityContext, Verb};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

/// Runs one kind through its whole life: create, create again, update, get,
/// list, delete, delete again, and get and update once it is gone.
/// `$field` is a text field of the entity that the update changes - to
/// "renamed", or to `$new` where given - `$key` what the entity is stored
/// under.
macro_rules! lifecycle {
    ($store:expr, $value:expr, $key:expr, $($field:ident).+, $entity:literal,
     $create:ident, $get:ident, $update:ident, $delete:ident, $list:ident) => {
        lifecycle!(
            $store,
            $value,
            $key,
            $($field).+ = "renamed"
                .to_string()
                .try_into()
                .expect(concat!($entity, ": a valid value")),
            $entity,
            $create,
            $get,
            $update,
            $delete,
            $list
        )
    };
    ($store:expr, $value:expr, $key:expr, $($field:ident).+ = $new:expr, $entity:literal,
     $create:ident, $get:ident, $update:ident, $delete:ident, $list:ident) => {{
        let store = $store;
        let ctx = SecurityContext::default();
        let mut value = $value;

        store.$create(&ctx, &mut value).await.expect(concat!($entity, ": create"));
        let conflict = store.$create(&ctx, &mut value).await;
        assert!(
            matches!(conflict, Err(StoreError::Conflict(_))),
            concat!($entity, ": creating twice is a conflict - its id before its name -, got {:?}"),
            conflict
        );

        value.$($field).+ = $new;
        store.$update(&ctx, &mut value).await.expect(concat!($entity, ": update"));
        let found = store.$get(&ctx, ($key)(&value)).await.expect(concat!($entity, ": get"));
        assert_eq!(found.$($field).+, value.$($field).+, concat!($entity, ": get sees the update"));

        let listed = store
            .$list(&ctx, &Query::all())
            .await
            .map(|page| page.items)
            .expect(concat!($entity, ": list"));
        assert_eq!(listed.len(), 1, concat!($entity, ": list holds exactly what was created"));
        assert!(($key)(&listed[0]) == ($key)(&value), concat!($entity, ": list holds the entity"));

        assert!(
            store
                .$delete(&ctx, ($key)(&value), &Removal::now(ctx.caller_id))
                .await
                .expect(concat!($entity, ": delete")),
            concat!($entity, ": delete reports the removal")
        );
        assert!(
            !store
                .$delete(&ctx, ($key)(&value), &Removal::now(ctx.caller_id))
                .await
                .expect(concat!($entity, ": delete again")),
            concat!($entity, ": deleting again removes nothing")
        );

        let gone = store.$get(&ctx, ($key)(&value)).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { entity: $entity, .. })),
            concat!($entity, ": get after delete is NotFound, got {:?}"),
            gone
        );
        let gone = store.$update(&ctx, &mut value).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { entity: $entity, .. })),
            concat!($entity, ": update after delete is NotFound, got {:?}"),
            gone
        );
        assert!(
            store
                .$list(&ctx, &Query::all())
                .await
                .map(|page| page.items)
                .expect(concat!($entity, ": list"))
                .is_empty(),
            concat!($entity, ": list is empty after delete")
        );
        let taken = store.$create(&ctx, &mut value).await;
        assert!(
            matches!(taken, Err(StoreError::Conflict(_))),
            concat!($entity, ": its id stays taken once it is deleted, got {:?}"),
            taken
        );
    }};
}

fn scoped(name: &str) -> ScopedName {
    ScopedName::new(name, Scope::GlobalScope).unwrap()
}

fn session_template() -> SessionTemplate {
    SessionTemplate {
        channels: vec![ChannelTemplate {
            components: moderation_components(None, Some("broadcast_policy")),
            ..make_channel_template("general")
        }],
        ..make_template("pairing")
    }
}

fn session() -> Session {
    Session { name: Name::new("session").unwrap(), ..bare_session(SessionId::new()) }
}

fn channel() -> Channel {
    make_channel(SessionId::new(), "general")
}

fn user(username: &str) -> User {
    User { roles: vec![RoleId::new()], ..make_user(username) }
}

fn workspace(owner: UserId) -> Workspace {
    workspace_named(ScopedName::new("docs", Scope::UserScope { user_id: owner }).unwrap())
}

fn group(owner: UserId) -> Group {
    group_named(ScopedName::new("staff", Scope::UserScope { user_id: owner }).unwrap())
}

fn project(owner: UserId) -> Project {
    project_named(ScopedName::new("report", Scope::UserScope { user_id: owner }).unwrap())
}

/// A shared project of `name`, owned by the user whose scope it lies in,
/// else by another.
fn project_named(name: ScopedName) -> Project {
    let owner = owner_where(&name.scope);
    Project::new(name, owner)
}

/// The user whose scope `scope` is, else another: who owns what is made
/// there.
fn owner_where(scope: &Scope) -> ActorId {
    match scope {
        Scope::UserScope { user_id } => ActorId::User(*user_id),
        _ => ActorId::User(UserId::new()),
    }
}

/// A team of `name`, owned by the user whose scope it lies in, else by
/// another.
fn group_named(name: ScopedName) -> Group {
    let owner = owner_where(&name.scope);
    Group::team(name, owner)
}

/// A workspace of `name`, owned by the user whose scope it lies in, else by
/// another.
fn workspace_named(name: ScopedName) -> Workspace {
    let owner = owner_where(&name.scope);
    Workspace::new(name, "main", Classification::CHANNEL_DEFAULT, owner)
}

define_id!(FolderId);

/// A kind with parts that have access lists of their own (issue 328): a folder of documents, each
/// published in a channel and read by whom its own list names, as an artifact of the plugin
/// `caelumora-artifacts` has versions. None of the kernel's kinds has such parts, so the suite
/// brings one, to ask for what lies within an element of a collection in an element of a
/// collection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    id: FolderId,
    documents: Vec<Document>,
    security_attributes: SecurityAttributes,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    record: StoreRecord,
}

/// A part of a `Folder`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Document {
    session_id: SessionId,
    channel_id: ChannelId,
    acl: Vec<AclEntry>,
}

/// What a query of folders may name, as `ArtifactField` of the plugin
/// does: those of a document lie within an element of `Documents`, those of
/// an entry within an element of `Acl` or `DocumentAcl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderField {
    Owner,
    Acl,
    Documents,
    DocumentSession,
    DocumentChannel,
    DocumentAcl,
    Subject,
}

impl Field for FolderField {
    fn path(self) -> &'static [&'static str] {
        match self {
            FolderField::Owner => &["security_attributes", "owner_id"],
            FolderField::Acl => &["security_attributes", "acl"],
            FolderField::Documents => &["documents"],
            FolderField::DocumentSession => &["session_id"],
            FolderField::DocumentChannel => &["channel_id"],
            FolderField::DocumentAcl => &["acl"],
            FolderField::Subject => &["subject"],
        }
    }
}

impl Folder {
    /// A folder of `owner` with one document, published in a channel of a
    /// session of its own.
    fn of(owner: UserId) -> Self {
        let document = Document {
            session_id: SessionId::new(),
            channel_id: ChannelId::new(),
            acl: Vec::new(),
        };
        Self {
            id: FolderId::new(),
            documents: vec![document],
            security_attributes: SecurityAttributes::owned_by(ActorId::User(owner)),
            record: StoreRecord::default(),
        }
    }
}

impl Secured for Folder {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl Stored for Folder {
    const KIND: EntityKind = EntityKind::new("folder");
    type Id = FolderId;
    type Within = NoEntity;
    type Field = FolderField;

    fn id(&self) -> FolderId {
        self.id
    }

    fn address(&self) -> FolderId {
        self.id()
    }

    fn record(&self) -> &StoreRecord {
        &self.record
    }

    fn record_mut(&mut self) -> &mut StoreRecord {
        &mut self.record
    }
}

fn bundle() -> ComponentBundle {
    ComponentBundle::new(
        scoped("search"),
        ComponentConfig { component_nodes: vec![ComponentDescriptor::new("search", "web_search")] },
        SecurityAttributes::systems(),
    )
}

/// A store answers a query of a list (issue 293): those that meet its
/// filter - fields of the entity, of an element of a collection in it, of
/// an element of a collection in that -, in the order of their ids, in pages
/// of its limit, each going on after the cursor the one before handed out.
/// Asked of `folders`, a kind with parts (`Folder`), as a plugin's kind may
/// have them.
pub async fn queries_reach_parts(folders: &dyn EntityStore<Folder>) {
    let ctx = SecurityContext::system();
    let (alice, bob) = (UserId::new(), UserId::new());
    let (session, channel) = (SessionId::new(), ChannelId::new());
    let bobs = Subject::Actor(ActorId::User(bob));
    let mut made = Vec::new();
    for (index, owner) in [alice, alice, bob, alice, bob].into_iter().enumerate() {
        let mut folder = Folder::of(owner);
        match index {
            // A document published in the channel asked about.
            1 => {
                (folder.documents[0].session_id, folder.documents[0].channel_id) =
                    (session, channel)
            }
            // Shared with bob as a whole.
            3 => {
                folder.security_attributes.acl.push(AclEntry { subject: bobs, grant: Grant::Read })
            }
            // A document of it shared with bob, published elsewhere in the session.
            4 => {
                folder.documents[0].session_id = session;
                folder.documents[0].acl.push(AclEntry { subject: bobs, grant: Grant::Read });
            }
            _ => {}
        }
        folders.create(&ctx, &mut folder).await.expect("a folder");
        made.push(folder.id);
    }
    let ids = |page: &[Folder]| page.iter().map(|f| f.id).collect::<Vec<_>>();
    let mut sorted = made.clone();
    sorted.sort();
    let listed = folders.list(&ctx, &Query::all()).await.expect("all of them");
    assert_eq!(ids(&listed.items), sorted, "in the order of their ids");
    assert!(listed.next.is_none());

    let owned = Filter::eq(FolderField::Owner, ActorId::User(bob));
    let found = folders.list(&ctx, &Query::filtered(owned)).await.unwrap();
    let mut bobs_own = vec![made[2], made[4]];
    bobs_own.sort();
    assert_eq!(ids(&found.items), bobs_own, "a field of the entity");

    let place = Filter::And(vec![
        Filter::eq(FolderField::DocumentSession, session),
        Filter::eq(FolderField::DocumentChannel, channel),
    ]);
    let published = folders
        .list(&ctx, &Query::filtered(Filter::any(FolderField::Documents, place)))
        .await
        .unwrap();
    assert_eq!(
        ids(&published.items),
        [made[1]],
        "a document published in the channel, not one elsewhere in the session"
    );

    let named = Filter::eq(FolderField::Subject, bobs);
    let shared = Filter::Or(vec![
        Filter::any(FolderField::Acl, named.clone()),
        Filter::any(FolderField::Documents, Filter::any(FolderField::DocumentAcl, named)),
    ]);
    let mut with_bob = vec![made[3], made[4]];
    with_bob.sort();
    assert_eq!(
        ids(&folders.list(&ctx, &Query::filtered(shared)).await.unwrap().items),
        with_bob,
        "an entry of its list or of a document's"
    );

    let mut paged = Vec::new();
    let mut query = Query::all().limited(2);
    loop {
        let page = folders.list(&ctx, &query).await.unwrap();
        assert!(page.items.len() <= 2, "at most its limit");
        paged.extend(ids(&page.items));
        match page.next {
            Some(cursor) => query = Query::all().limited(2).after(cursor),
            None => break,
        }
    }
    assert_eq!(paged, sorted, "the pages, one after the other, are the whole list");
}

/// A store answers a query by the fields of the kernel's kinds: by scope, by the session of a
/// channel, by a participant, by a member.
pub async fn queries_behave(stores: &EntityStores) {
    use caelumora_domain::channel::{ChannelField, Participant};
    let ctx = SecurityContext::system();
    let (alice, bob) = (UserId::new(), UserId::new());
    // By scope, by the session of a channel, by a participant.
    let session_id = SessionId::new();
    let mut in_session = Personality {
        name: ScopedName::new("in-session", Scope::SessionScope { session_id }).unwrap(),
        ..make_personality("assistant")
    };
    let mut in_channel = Personality {
        name: ScopedName::new(
            "in-channel",
            Scope::ChannelScope { session_id, channel_id: ChannelId::new() },
        )
        .unwrap(),
        ..make_personality("assistant")
    };
    let mut elsewhere = make_personality("elsewhere");
    for personality in [&mut in_session, &mut in_channel, &mut elsewhere] {
        stores.personalities.create(&ctx, personality).await.unwrap();
    }
    let holder = Scope::SessionScope { session_id };
    let lying = stores
        .personalities
        .list(&ctx, &Query::filtered(Filter::lying_within(&holder)))
        .await
        .unwrap();
    let mut expected = vec![in_session.id, in_channel.id];
    expected.sort();
    assert_eq!(
        lying.items.iter().map(|p| p.id).collect::<Vec<_>>(),
        expected,
        "what lies in the session or a channel of it"
    );

    let agent = AgentId::new();
    let mut with_agent = self::session();
    with_agent.participants.push(Participant::Agent(agent));
    let mut without = self::session();
    stores.sessions.create(&ctx, &mut with_agent).await.unwrap();
    stores.sessions.create(&ctx, &mut without).await.unwrap();
    let found = stores
        .sessions
        .list(&ctx, &Query::filtered(Filter::with_participant(ActorId::Agent(agent))))
        .await
        .unwrap();
    assert_eq!(
        found.items.iter().map(|s| s.id).collect::<Vec<_>>(),
        [with_agent.id],
        "a participant, the whole element"
    );

    let mut of_it = Channel { session_id: with_agent.id, ..self::channel() };
    stores.channels.create(&ctx, &mut of_it).await.unwrap();
    stores
        .channels
        .create(&ctx, &mut Channel { session_id: without.id, ..self::channel() })
        .await
        .unwrap();
    let found = stores
        .channels
        .list(&ctx, &Query::filtered(Filter::eq(ChannelField::Session, with_agent.id)))
        .await
        .unwrap();
    assert_eq!(
        found.items.iter().map(|c| c.id).collect::<Vec<_>>(),
        [of_it.id],
        "the channels of a session"
    );

    // By a member (issue 308).
    let mut his = group(alice);
    his.members.push(ActorId::User(bob));
    stores.groups.create(&ctx, &mut his).await.unwrap();
    stores.groups.create(&ctx, &mut group(UserId::new())).await.unwrap();
    let belonging = Filter::with_member(ActorId::User(bob));
    let found = stores.groups.list(&ctx, &Query::filtered(belonging)).await.unwrap();
    assert_eq!(
        found.items.iter().map(|g| g.id).collect::<Vec<_>>(),
        [his.id],
        "the groups of a member, not those of their owner"
    );
}

/// A definition of a kind is found by its name in exactly its scope (issue
/// 178): compared as names are, not in another scope, not once deleted.
/// `$make` makes one of a `ScopedName`.
macro_rules! found_by_name {
    ($store:expr, $make:expr, $entity:literal, $create:ident, $delete:ident, $find:ident) => {{
        let store = $store;
        let ctx = SecurityContext::default();
        let user_id = UserId::new();
        let mut global = ($make)(ScopedName::new("Helper", Scope::GlobalScope).unwrap());
        let mut users = ($make)(ScopedName::new("helper", Scope::UserScope { user_id }).unwrap());
        store.$create(&ctx, &mut global).await.expect(concat!($entity, ": create"));
        store.$create(&ctx, &mut users).await.expect(concat!($entity, ": create"));

        let found = store
            .$find(&ctx, &ScopedName::new("helper", Scope::GlobalScope).unwrap())
            .await
            .expect(concat!($entity, ": found by name"));
        assert_eq!(
            found.id, global.id,
            concat!($entity, ": the one in that scope, compared as names are")
        );
        let found = store
            .$find(&ctx, &ScopedName::new("HELPER", Scope::UserScope { user_id }).unwrap())
            .await
            .expect(concat!($entity, ": found by name"));
        assert_eq!(found.id, users.id, concat!($entity, ": the one in the user's scope"));
        let elsewhere = store
            .$find(
                &ctx,
                &ScopedName::new("helper", Scope::SessionScope { session_id: SessionId::new() })
                    .unwrap(),
            )
            .await;
        assert!(
            matches!(elsewhere, Err(StoreError::NotFound { entity: $entity, .. })),
            concat!($entity, ": not in a scope it does not lie in, got {:?}"),
            elsewhere
        );

        store
            .$delete(&ctx, global.id, &Removal::now(ctx.caller_id))
            .await
            .expect(concat!($entity, ": delete"));
        let deleted = store.$find(&ctx, &global.scoped_name()).await;
        assert!(
            matches!(deleted, Err(StoreError::NotFound { entity: $entity, .. })),
            concat!($entity, ": not once deleted, got {:?}"),
            deleted
        );
    }};
}

/// Every kind of entity goes through the same life; users are also found
/// by name, and so are definitions in their scope.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
pub async fn entity_store_behaves(stores: &EntityStores) {
    lifecycle!(
        stores.personalities.as_ref(),
        make_personality("assistant"),
        |v: &Personality| v.id,
        name.name,
        "personality",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.session_templates.as_ref(),
        session_template(),
        |v: &SessionTemplate| v.id,
        name.name,
        "session_template",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.agents.as_ref(),
        Agent::new(scoped("assistant-1"), PersonalityId::new(), ActorId::User(UserId::new())),
        |v: &Agent| v.id,
        name.name,
        "agent",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.sessions.as_ref(),
        session(),
        |v: &Session| v.id,
        name,
        "session",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.channels.as_ref(),
        channel(),
        |v: &Channel| v.id,
        name,
        "channel",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.users.as_ref(),
        user("alice"),
        |v: &User| v.id,
        username,
        "user",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.user_profiles.as_ref(),
        UserProfile::new(UserId::new(), None),
        |v: &UserProfile| v.user_id(),
        introduction = Some(Introduction::new("renamed").unwrap()),
        "user_profile",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.workspaces.as_ref(),
        workspace(UserId::new()),
        |v: &Workspace| v.id,
        name.name,
        "workspace",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.groups.as_ref(),
        group(UserId::new()),
        |v: &Group| v.id,
        name.name,
        "group",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.projects.as_ref(),
        project(UserId::new()),
        |v: &Project| v.id,
        name.name,
        "project",
        create,
        get,
        update,
        delete,
        list
    );
    lifecycle!(
        stores.component_bundles.as_ref(),
        bundle(),
        |v: &ComponentBundle| v.id,
        name.name,
        "component_bundle",
        create,
        get,
        update,
        delete,
        list
    );

    let ctx = SecurityContext::default();
    let mut alice = user("alice");
    stores.users.create(&ctx, &mut alice).await.expect("create user");
    stores.users.create(&ctx, &mut user("bob")).await.expect("create user");
    let found =
        stores.users.find_by_name(&ctx, &scoped("alice")).await.expect("alice is found by name");
    assert_eq!(found.id, alice.id);
    let missing = stores.users.find_by_name(&ctx, &scoped("carol")).await;
    assert!(
        matches!(missing, Err(StoreError::NotFound { entity: "user", .. })),
        "an unknown name is NotFound, got {missing:?}"
    );

    // A template that would make sessions it can never lie in (issue 178).
    let ctx = SecurityContext::default();
    let mut in_session = SessionTemplate {
        name: ScopedName::new("nested", Scope::SessionScope { session_id: SessionId::new() })
            .unwrap(),
        ..session_template()
    };
    let refused = stores.session_templates.create(&ctx, &mut in_session).await;
    assert!(
        matches!(refused, Err(StoreError::Validation(_))),
        "a template of a session's scope is not stored, got {refused:?}"
    );
    let mut template = session_template();
    stores.session_templates.create(&ctx, &mut template).await.expect("a global one is");
    let mut moved = SessionTemplate {
        name: ScopedName::new(
            "nested",
            Scope::ChannelScope { session_id: SessionId::new(), channel_id: ChannelId::new() },
        )
        .unwrap(),
        ..template
    };
    let refused = stores.session_templates.update(&ctx, &mut moved).await;
    assert!(
        matches!(refused, Err(StoreError::Validation(_))),
        "nor moved into a channel's, got {refused:?}"
    );

    found_by_name!(
        stores.personalities.as_ref(),
        |name| Personality { name, ..make_personality("assistant") },
        "personality",
        create,
        delete,
        find_by_name
    );
    found_by_name!(
        stores.session_templates.as_ref(),
        |name| SessionTemplate { name, id: SessionTemplateId::new(), ..session_template() },
        "session_template",
        create,
        delete,
        find_by_name
    );
    found_by_name!(
        stores.agents.as_ref(),
        |name| Agent::new(name, PersonalityId::new(), ActorId::User(UserId::new())),
        "agent",
        create,
        delete,
        find_by_name
    );

    found_by_name!(
        stores.component_bundles.as_ref(),
        |name| ComponentBundle { name, ..bundle() },
        "component_bundle",
        create,
        delete,
        find_by_name
    );

    found_by_name!(
        stores.workspaces.as_ref(),
        workspace_named,
        "workspace",
        create,
        delete,
        find_by_name
    );
    let systems = stores
        .workspaces
        .create(
            &ctx,
            &mut Workspace {
                security_attributes: SecurityAttributes::systems(),
                ..workspace(UserId::new())
            },
        )
        .await;
    assert!(
        matches!(systems, Err(StoreError::Validation(_))),
        "workspace: one that belongs to no user is not stored, got {systems:?}"
    );
    // Every entity has an owner (issue 491), whatever its kind.
    let mut nobodys = Personality {
        security_attributes: SecurityAttributes::owned_by(ActorId::None),
        ..make_personality("nobodys")
    };
    let created = stores.personalities.create(&ctx, &mut nobodys).await;
    assert!(
        matches!(created, Err(StoreError::Validation(_))),
        "personality: one of nobody is not stored, got {created:?}"
    );

    found_by_name!(stores.groups.as_ref(), group_named, "group", create, delete, find_by_name);
    let stray = stores
        .groups
        .create(
            &ctx,
            &mut Group {
                name: ScopedName::new(
                    "participants",
                    Scope::SessionScope { session_id: SessionId::new() },
                )
                .unwrap(),
                ..group(UserId::new())
            },
        )
        .await;
    assert!(
        matches!(stray, Err(StoreError::Validation(_))),
        "group: one in a session's scope that is not its participants is not stored, got {stray:?}"
    );

    found_by_name!(
        stores.projects.as_ref(),
        project_named,
        "project",
        create,
        delete,
        find_by_name
    );
    let session_id = SessionId::new();
    let mut own = Project::own_of(session_id, ActorId::User(UserId::new()));
    stores.projects.create(&ctx, &mut own).await.expect("project: a session's own");
    let found = stores
        .projects
        .find_by_name(&ctx, &own.scoped_name())
        .await
        .expect("project: a session's own, found by its name there");
    assert_eq!(found.id, own.id);
    let refused = [
        Project {
            name: ScopedName::new("report", Scope::SessionScope { session_id }).unwrap(),
            ..project(UserId::new())
        },
        Project {
            members: vec![UserId::new()],
            ..Project::own_of(SessionId::new(), ActorId::User(UserId::new()))
        },
        Project { security_attributes: SecurityAttributes::systems(), ..project(UserId::new()) },
    ];
    for mut project in refused {
        let stored = stores.projects.create(&ctx, &mut project).await;
        assert!(
            matches!(stored, Err(StoreError::Validation(_))),
            "project: not stored - {:?}, got {stored:?}",
            project.name
        );
    }
}

/// Of one kind, a name is unique in its name space (issue 250): creating,
/// renaming and restoring under a name another has there is refused,
/// compared as names are; in another name space, or once the other is
/// deleted, it is free. `$make` makes one of a name in one name space,
/// `$elsewhere` one in another, `$rename` renames one where it is.
macro_rules! unique_by_name {
    (
        $store:expr,
        $make:expr,
        $(elsewhere: $elsewhere:expr,)?
        rename: $rename:expr,
        $entity:literal,
        $create:ident,
        $update:ident,
        $delete:ident,
        $restore:ident
    ) => {{
        let store = $store;
        let ctx = SecurityContext::default();
        let taken = |result| matches!(result, Err(StoreError::NameTaken { entity: $entity }));

        let mut first = ($make)("Helper");
        store.$create(&ctx, &mut first).await.expect(concat!($entity, ": create"));
        let mut second = ($make)("helper");
        assert!(
            taken(store.$create(&ctx, &mut second).await),
            concat!($entity, ": a name taken in its name space, compared as names are")
        );
        $(
            store
                .$create(&ctx, &mut ($elsewhere)("helper"))
                .await
                .expect(concat!($entity, ": the name is free in another name space"));
        )?

        let mut other = ($make)("Other");
        store.$create(&ctx, &mut other).await.expect(concat!($entity, ": create"));
        assert!(
            taken(store.$update(&ctx, &mut ($rename)(other.clone(), "HELPER")).await),
            concat!($entity, ": nor renamed to it")
        );
        other = ($rename)(other, "other");
        store
            .$update(&ctx, &mut other)
            .await
            .expect(concat!($entity, ": renamed to what is still its own name"));
        other = ($rename)(other, "Another");
        store.$update(&ctx, &mut other).await.expect(concat!($entity, ": renamed to a free one"));

        store
            .$delete(&ctx, first.id, &Removal::now(ctx.caller_id))
            .await
            .expect(concat!($entity, ": delete"));
        store
            .$create(&ctx, &mut second)
            .await
            .expect(concat!($entity, ": what is deleted holds no name"));
        assert!(
            taken(store.$restore(&ctx, first.id).await.map(drop)),
            concat!($entity, ": and is not restored under one taken meanwhile")
        );
        store
            .$update(&ctx, &mut ($rename)(second, "Helper 2"))
            .await
            .expect(concat!($entity, ": rename"));
        store
            .$restore(&ctx, first.id)
            .await
            .expect(concat!($entity, ": once it is free again, it is"));
    }};
}

/// Names are unique per kind in their name space (issue 250), for every
/// kind that is `Scoped`.
#[expect(clippy::too_many_lines, reason = "to be split, longer since laid out (issue 624)")]
pub async fn names_are_unique(stores: &EntityStores) {
    let user_id = UserId::new();
    let in_scope = |name: &str, scope: &Scope| ScopedName::new(name, scope.clone()).unwrap();
    let (global, users) = (Scope::GlobalScope, Scope::UserScope { user_id });
    unique_by_name!(
        stores.personalities.as_ref(),
        |name| Personality { name: in_scope(name, &global), ..make_personality("assistant") },
        elsewhere: |name| Personality {
            name: in_scope(name, &users),
            ..make_personality("assistant")
        },
        rename: |value: Personality, name| Personality {
            name: in_scope(name, &value.name.scope),
            ..value
        },
        "personality",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.session_templates.as_ref(),
        |name| SessionTemplate {
            name: in_scope(name, &global),
            id: SessionTemplateId::new(),
            ..session_template()
        },
        elsewhere: |name| SessionTemplate {
            name: in_scope(name, &users),
            id: SessionTemplateId::new(),
            ..session_template()
        },
        rename: |value: SessionTemplate, name| SessionTemplate {
            name: in_scope(name, &value.name.scope),
            ..value
        },
        "session_template",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.agents.as_ref(),
        |name| {
            Agent::new(in_scope(name, &global), PersonalityId::new(), ActorId::User(UserId::new()))
        },
        elsewhere: |name| {
            Agent::new(in_scope(name, &users), PersonalityId::new(), ActorId::User(UserId::new()))
        },
        rename: |value: Agent, name| Agent { name: in_scope(name, &value.name.scope), ..value },
        "agent",
        create,
        update,
        delete,
        restore
    );
    let (session_id, other_session) = (SessionId::new(), SessionId::new());
    unique_by_name!(
        stores.channels.as_ref(),
        |name| Channel {
            name: Name::new(name).unwrap(),
            session_id,
            id: ChannelId::new(),
            ..channel()
        },
        elsewhere: |name| Channel {
            name: Name::new(name).unwrap(),
            session_id: other_session,
            id: ChannelId::new(),
            ..channel()
        },
        rename: |value: Channel, name| Channel { name: Name::new(name).unwrap(), ..value },
        "channel",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.users.as_ref(),
        user,
        rename: |value: User, name| User { username: Name::new(name).unwrap(), ..value },
        "user",
        create,
        update,
        delete,
        restore
    );
    let (alice, bob) = (UserId::new(), UserId::new());
    unique_by_name!(
        stores.workspaces.as_ref(),
        |name| Workspace {
            name: in_scope(name, &global),
            id: WorkspaceId::new(),
            ..workspace(alice)
        },
        elsewhere: |name| Workspace {
            name: in_scope(name, &Scope::UserScope { user_id: bob }),
            id: WorkspaceId::new(),
            ..workspace(bob)
        },
        rename: |value: Workspace, name| Workspace {
            name: in_scope(name, &value.name.scope),
            ..value
        },
        "workspace",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.groups.as_ref(),
        |name| Group { name: in_scope(name, &global), id: GroupId::new(), ..group(alice) },
        elsewhere: |name| Group {
            name: in_scope(name, &Scope::UserScope { user_id: bob }),
            id: GroupId::new(),
            ..group(bob)
        },
        rename: |value: Group, name| Group { name: in_scope(name, &value.name.scope), ..value },
        "group",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.projects.as_ref(),
        |name| Project { name: in_scope(name, &global), id: ProjectId::new(), ..project(alice) },
        elsewhere: |name| Project {
            name: in_scope(name, &Scope::UserScope { user_id: bob }),
            id: ProjectId::new(),
            ..project(bob)
        },
        rename: |value: Project, name| Project {
            name: in_scope(name, &value.name.scope),
            ..value
        },
        "project",
        create,
        update,
        delete,
        restore
    );
    unique_by_name!(
        stores.component_bundles.as_ref(),
        |name| ComponentBundle {
            name: in_scope(name, &global),
            id: ComponentBundleId::new(),
            ..bundle()
        },
        elsewhere: |name| ComponentBundle {
            name: in_scope(name, &users),
            id: ComponentBundleId::new(),
            ..bundle()
        },
        rename: |value: ComponentBundle, name| ComponentBundle {
            name: in_scope(name, &value.name.scope),
            ..value
        },
        "component_bundle",
        create,
        update,
        delete,
        restore
    );

    // Moved into a scope where its name is taken.
    let ctx = SecurityContext::default();
    let mut mine =
        Agent::new(in_scope("Moving", &users), PersonalityId::new(), ActorId::User(UserId::new()));
    stores.agents.create(&ctx, &mut mine).await.expect("create");
    stores
        .agents
        .create(
            &ctx,
            &mut Agent::new(
                in_scope("moving", &global),
                PersonalityId::new(),
                ActorId::User(UserId::new()),
            ),
        )
        .await
        .expect("create");
    let moved =
        stores.agents.update(&ctx, &mut Agent { name: in_scope("Moving", &global), ..mine }).await;
    assert!(
        matches!(moved, Err(StoreError::NameTaken { entity: "agent" })),
        "nor moved where its name is taken: {moved:?}"
    );

    // Sessions have names, but no unique ones.
    stores.sessions.create(&ctx, &mut session()).await.expect("create");
    stores.sessions.create(&ctx, &mut session()).await.expect("a second session of the same name");
}

/// A name is taken also by what the caller may not read (issue 250): the
/// store must ask an `OwnershipPolicy`.
pub async fn names_are_unique_beyond_what_is_read(stores: &EntityStores) {
    let as_user = |id: UserId| {
        SecurityContext::new(ActorId::User(id), Default::default(), Default::default())
    };
    let (alice, bob) = (UserId::new(), UserId::new());
    let owned_by = |name: &str, owner: UserId| {
        Agent::new(
            ScopedName::new(name, Scope::GlobalScope).unwrap(),
            PersonalityId::new(),
            ActorId::User(owner),
        )
    };
    stores
        .agents
        .create(&as_user(alice), &mut owned_by("Helper", alice))
        .await
        .expect("alice makes hers");
    let hidden = stores
        .agents
        .find_by_name(&as_user(bob), &ScopedName::new("helper", Scope::GlobalScope).unwrap())
        .await;
    assert!(
        matches!(hidden, Err(StoreError::NotFound { .. })),
        "bob does not see hers: {hidden:?}"
    );
    let refused = stores.agents.create(&as_user(bob), &mut owned_by("helper", bob)).await;
    assert!(
        matches!(refused, Err(StoreError::NameTaken { entity: "agent" })),
        "but cannot take its name: {refused:?}"
    );
}

/// The behaviour every store of the states owes (issue 657), over the core of `states`: its own
/// and that of the read sides over it, of every kind of state - the domain's and one of the
/// suite's own (`Tally`) -, run once per backend.
pub async fn states_behave(states: Arc<dyn StateStore>) {
    let histories = Histories::over(Arc::clone(&states));
    let transcripts = Transcripts::over(Arc::clone(&states));
    let store = states.as_ref();
    state_store_behaves(store).await;
    work_under_way_is_indexed(store).await;
    states_are_deleted_by_their_holder(store).await;
    a_state_put_anew_after_its_deletion_reads_whole(store).await;
    a_kind_of_its_own_is_kept_as_any(store).await;
    history_store_behaves(store, &histories).await;
    heard_calls_are_found_in_a_history(store, &histories).await;
    what_a_message_declines_is_kept(store, &histories).await;
    transcript_store_behaves(store, &transcripts).await;
    transcripts_keep_a_branch_per_thread(store).await;
    given_store_behaves(store, &transcripts).await;
    a_put_sent_again_changes_nothing(store, &histories, &transcripts).await;
}

/// A kind of state of the suite's own (issue 657), as `Folder` is a kind of entity: what no backend
/// knows of - a label and the notes it names in its document, a chain of its own name folded as it
/// is written (`MARKS`), and values kept by digest (`NOTES`) -, so that the suite holds that a new
/// kind of state, or part of one, changes no backend.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Tally {
    /// What it is called.
    label: String,
    /// The notes it names, which are loaded with it.
    named: Vec<Digest>,
    /// Its chain, folded as it is written.
    #[serde(skip)]
    marks: History,
    /// Its notes, kept by digest.
    #[serde(skip)]
    notes: Kept<String>,
}

impl Tally {
    /// Its chain.
    const MARKS: &'static str = "marks";
    /// Its values kept by digest.
    const NOTES: KeptKind<String> = KeptKind::new("notes");
}

/// What changed of a `Tally`: its document, whole, at every put.
#[derive(Debug, Serialize, Deserialize)]
enum TallyChange {
    Document { label: String, named: Vec<Digest> },
}

impl Journaled for Tally {
    type Change = TallyChange;

    fn changes(&self) -> Vec<Self::Change> {
        vec![TallyChange::Document { label: self.label.clone(), named: self.named.clone() }]
    }

    fn mark_stored(&mut self) {}

    fn apply(&mut self, change: Self::Change) -> Result<(), String> {
        let TallyChange::Document { label, named } = change;
        self.label = label;
        self.named = named;
        Ok(())
    }
}

/// Kept by its channel and a user in it.
impl State for Tally {
    const KIND: StateKind = StateKind::new("tally");
    type Key = (UserId, ChannelId);

    fn parts(&mut self) -> Vec<Part<'_>> {
        let named = self.named.clone();
        vec![
            Part::kept(Self::NOTES, &mut self.notes, named),
            Part::chain(Self::MARKS, HeldFrom::new(&mut self.marks, Position::START, &HistoryFold)),
        ]
    }
}

/// A kind of state no backend knows of is put, read, folded and deleted as any (`Tally`).
async fn a_kind_of_its_own_is_kept_as_any(store: &dyn StateStore) {
    use caelumora_domain::message::testing::{id, make_message};
    let (user, channel) = (UserId::new(), ChannelId::new());
    let context = context_in(channel);
    let mut tally = Tally { label: "counted".to_string(), ..Tally::default() };
    let note = digest::prompt("a note");
    tally.notes.keep(note, || "a note".to_string());
    tally.named.push(note);
    tally.notes.keep(digest::prompt("unnamed"), || "unnamed".to_string());
    tally.marks.extend(&context, (1..=3).map(|n| make_message(id(n))).collect());
    store.put((user, channel), &mut tally).await.expect("put");
    assert!(tally.notes.changes().is_empty(), "its parts marked stored");

    let read = store.get::<Tally>((user, channel)).await.expect("get").expect("stored");
    assert_eq!(read.label, "counted", "its document");
    assert_eq!(read.marks.digest(), tally.marks.digest(), "its chain whole");
    assert_eq!(read.notes.get(&note).map(String::as_str), Some("a note"), "the notes it names");
    assert_eq!(read.notes.len(), 1, "and no other");
    let marks = PartKey::new(Tally::KIND, (user, channel).into(), Tally::MARKS);
    let items = store.items(marks, None).await.expect("items");
    assert_eq!(items.len(), 3, "what its chain folds");
    let folded = store.folded(marks).await.expect("folded");
    assert_eq!(folded.map(|kept| kept.end), Some(Position::new(3)), "up to its end");

    let mut more = read;
    more.label = "counted again".to_string();
    more.marks.push(&context, make_message(id(4)));
    store.put((user, channel), &mut more).await.expect("put");
    let read = store.get::<Tally>((user, channel)).await.expect("get").expect("stored");
    assert_eq!(
        (read.label.as_str(), read.marks.end()),
        ("counted again", Position::new(4)),
        "its journal replayed, its chain gone on"
    );
    let items = store.items(marks, None).await.expect("items");
    assert_eq!(items.len(), 4, "folded on");
    let folded = store.folded(marks).await.expect("folded");
    assert_eq!(folded.map(|kept| kept.end), Some(Position::new(4)), "up to its end again");

    store.delete_held_by(ActorId::User(user)).await.expect("deleted");
    assert!(store.get::<Tally>((user, channel)).await.expect("get").is_none(), "gone");
    let mut anew = Tally { label: "anew".to_string(), ..Tally::default() };
    anew.marks.push(&context, make_message(id(9)));
    store.put((user, channel), &mut anew).await.expect("put anew");
    let read = store.get::<Tally>((user, channel)).await.expect("get").expect("stored");
    assert_eq!(read.marks.digest(), anew.marks.digest(), "nothing of its parts left behind");
    assert!(read.notes.is_empty(), "none of its notes");
    let items = store.items(marks, None).await.expect("items");
    assert_eq!(items.len(), 1, "nothing of what was folded");
    store.delete_held_by(ActorId::User(user)).await.expect("deleted");
}

/// A state never stored is none, of every kind; deleting a channel's states takes its agents' and
/// its users' states in the channel along - of either kind - and nothing else.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn state_store_behaves(store: &dyn StateStore) {
    let (agent, other_agent, remote_agent) = (AgentId::new(), AgentId::new(), AgentId::new());
    let (channel, other_channel) = (ChannelId::new(), ChannelId::new());

    let missing = store.get::<AgentChannelState>((agent, channel)).await;
    assert!(missing.expect("no error").is_none(), "an agent's state never stored is none");
    let missing = store.get::<ChannelState>(channel).await;
    assert!(missing.expect("no error").is_none(), "a channel's state never stored is none");

    let mut in_turn = AgentChannelState::default();
    in_turn.threads.entry(ThreadId::default()).or_default().turn = Some(TurnState::default());
    store.put((agent, channel), &mut in_turn).await.expect("put agent channel state");
    store.put((other_agent, channel), &mut in_turn).await.expect("put agent channel state");
    store.put((agent, other_channel), &mut in_turn).await.expect("put agent channel state");
    assert!(
        store
            .get::<AgentChannelState>((agent, channel))
            .await
            .expect("get agent channel state")
            .expect("stored")
            .turn(ThreadId::default())
            .is_some(),
        "the stored state comes back"
    );

    // An external agent's: its transcript and its remote part.
    let mut talking = AgentChannelState::default();
    talking.remote.conversation = Some(ConversationId("c-1".to_string()));
    let hello = make_message(MessageId::new());
    talking.record.transcript.extend(ThreadId::default(), vec![hello]);
    store.put((remote_agent, channel), &mut talking).await.expect("put agent channel state");
    store.put((remote_agent, other_channel), &mut talking).await.expect("put agent channel state");
    let stored = store.get::<AgentChannelState>((remote_agent, channel)).await.expect("get");
    let stored = stored.expect("stored");
    assert_eq!(stored.remote, talking.remote, "the stored state comes back");
    assert_eq!(
        serde_json::to_value(talking.changes()).expect("json"),
        serde_json::to_value(stored.changes()).expect("json"),
        "what was put is marked stored: nothing pending beyond what a loaded state has"
    );
    assert_eq!(
        stored.record.transcript.digest(ThreadId::default()),
        talking.record.transcript.digest(ThreadId::default()),
        "with its transcript"
    );
    // Stored in a second put, as what changed since the first (issue 376).
    talking.record.transcript.extend(
        ThreadId::default(),
        vec![Message { content: Some("and more".to_string()), ..make_message(MessageId::new()) }],
    );
    store.put((remote_agent, channel), &mut talking).await.expect("put agent channel state");
    let stored = store.get::<AgentChannelState>((remote_agent, channel)).await.expect("get");
    let stored = stored.expect("stored");
    let positions = |state: &AgentChannelState| {
        let branch = state.record.transcript.entries(ThreadId::default());
        branch.map(|node| (node.seq, node.digest)).collect::<Vec<_>>()
    };
    assert_eq!(positions(&stored), positions(&talking), "every entry where it was added");
    assert_eq!(stored.record.transcript.end().get(), 2);

    store.put(channel, &mut ChannelState::new(channel)).await.expect("put channel state");
    store
        .put(other_channel, &mut ChannelState::new(other_channel))
        .await
        .expect("put channel state");
    let stored = store.get::<ChannelState>(channel).await.expect("get channel state");
    assert_eq!(stored.expect("stored").channel_id, channel);

    // A user's: what they read (issue 404).
    let (user, other_user) = (UserId::new(), UserId::new());
    let line = ThreadId::line(channel);
    let missing = store.get::<UserChannelState>((user, channel)).await;
    assert!(missing.expect("no error").is_none(), "a user's state never stored is none");
    let mark = ReadMark { position: Position::new(7), message: MessageId::new() };
    let mut read = UserChannelState::default();
    read.read_up_to(line, mark);
    store.put((user, channel), &mut read).await.expect("put user channel state");
    store.put((user, other_channel), &mut read).await.expect("put user channel state");
    read.read_up_to(line, ReadMark { position: Position::new(9), message: MessageId::new() });
    store.put((other_user, channel), &mut read).await.expect("put user channel state");
    assert_eq!(
        store.get::<UserChannelState>((user, channel)).await.expect("get").map(|s| s.read_in(line)),
        Some(Some(mark)),
        "the stored state comes back"
    );
    assert_eq!(
        store
            .get::<UserChannelState>((other_user, channel))
            .await
            .expect("get")
            .and_then(|state| state.read_in(line))
            .map(|read| read.position.get()),
        Some(9),
        "each user's own"
    );

    store.delete_channel(channel).await.expect("delete channel state");
    let gone = store.get::<ChannelState>(channel).await.expect("get");
    assert!(gone.is_none(), "the channel state is gone");
    for user in [user, other_user] {
        let gone = store.get::<UserChannelState>((user, channel)).await.expect("get");
        assert!(gone.is_none(), "the users' states in the channel are gone");
    }
    let kept = store.get::<UserChannelState>((user, other_channel)).await.expect("get");
    assert_eq!(kept.expect("kept").read_in(line), Some(mark), "other channels keep theirs");
    for agent in [agent, other_agent, remote_agent] {
        let gone = store.get::<AgentChannelState>((agent, channel)).await.expect("get");
        assert!(gone.is_none(), "the agents' states in the channel are gone, of either kind");
    }
    let kept = store.get::<AgentChannelState>((agent, other_channel)).await.expect("get");
    let kept = kept.expect("kept");
    assert!(kept.turn(ThreadId::default()).is_some(), "other channels keep theirs");

    store.put((agent, channel), &mut in_turn).await.expect("put agent channel state");
    store.delete_held_by(ActorId::Agent(agent)).await.expect("delete agent states");
    for channel in [channel, other_channel] {
        let gone = store.get::<AgentChannelState>((agent, channel)).await.expect("get");
        assert!(gone.is_none(), "the agent's states in every channel are gone");
    }
    let kept = store.get::<AgentChannelState>((remote_agent, other_channel)).await.expect("get");
    assert!(kept.expect("kept").remote.conversation.is_some(), "another agent's stay");
    store.delete_held_by(ActorId::Agent(agent)).await.expect("nothing to delete is no error");
    let kept = store.get::<ChannelState>(other_channel).await.expect("get");
    assert!(kept.is_some(), "other channels keep theirs");
    store.delete_channel(channel).await.expect("nothing left to delete is no error");
}

/// The states a holder holds go in every channel when it is deleted, whoever it is - an agent, a
/// user -, and those of everyone else stay (issue 657).
async fn states_are_deleted_by_their_holder(store: &dyn StateStore) {
    let (channel, other_channel) = (ChannelId::new(), ChannelId::new());
    let (user, other_user) = (UserId::new(), UserId::new());
    let agent = AgentId::new();
    let line = ThreadId::line(channel);
    let mut read = UserChannelState::default();
    read.read_up_to(line, ReadMark { position: Position::new(3), message: MessageId::new() });
    for channel in [channel, other_channel] {
        store.put((user, channel), &mut read.clone()).await.expect("put");
        store.put((other_user, channel), &mut read.clone()).await.expect("put");
        store.put((agent, channel), &mut AgentChannelState::default()).await.expect("put");
    }
    store.delete_held_by(ActorId::User(user)).await.expect("deleted");
    for channel in [channel, other_channel] {
        let gone = store.get::<UserChannelState>((user, channel)).await.expect("get");
        assert!(gone.is_none(), "the user's states in every channel are gone");
        let kept = store.get::<UserChannelState>((other_user, channel)).await.expect("get");
        assert!(kept.is_some(), "another user's stay");
        let kept = store.get::<AgentChannelState>((agent, channel)).await.expect("get");
        assert!(kept.is_some(), "an agent's stay");
    }
    store.delete_held_by(ActorId::User(user)).await.expect("nothing to delete is no error");
}

/// A state put anew under the key of one deleted - with its channel, or with its holder - reads its
/// parts whole, nothing of the deleted one's among them: deleting leaves no part behind, which a
/// state read without it would not show, but a chain kept further would take the new nodes for
/// what it holds already (issue 657).
async fn a_state_put_anew_after_its_deletion_reads_whole(store: &dyn StateStore) {
    use caelumora_domain::message::testing::{id, make_message};
    let channel = ChannelId::new();
    let agent = AgentId::new();
    let context = context_in(channel);
    let with_parts = |from: u128, to: u128| {
        let mut state = AgentChannelState::default();
        let messages = (from..to).map(|n| make_message(id(n))).collect();
        state.record.transcript.extend(ThreadId::default(), messages);
        state.record.keep_prompt(
            MessageRole::System,
            format!("told {from}"),
            PromptAt::Start,
            None,
        );
        state
    };
    for deleted_by_channel in [true, false] {
        let mut history = ChannelState::new(channel);
        history.extend(&context, (1..=3).map(|n| make_message(id(n))).collect());
        store.put(channel, &mut history).await.expect("put");
        store.put((agent, channel), &mut with_parts(1, 4)).await.expect("put");
        match deleted_by_channel {
            true => store.delete_channel(channel).await.expect("deleted"),
            false => store.delete_held_by(ActorId::Agent(agent)).await.expect("deleted"),
        }
        let mut anew = with_parts(7, 8);
        store.put((agent, channel), &mut anew).await.expect("put anew");
        let read = store.get::<AgentChannelState>((agent, channel)).await.expect("get");
        let read = read.expect("stored");
        let held: Vec<_> =
            read.record.transcript.messages(ThreadId::default()).iter().map(|m| m.id).collect();
        assert_eq!(held, [id(7)], "its transcript whole, deleted by channel: {deleted_by_channel}");
        assert_eq!(
            read.record.transcript.end(),
            anew.record.transcript.end(),
            "where its next node goes"
        );
        if deleted_by_channel {
            let mut fresh = ChannelState::new(channel);
            fresh.push(&context, make_message(id(9)));
            store.put(channel, &mut fresh).await.expect("put anew");
            let read = store.get::<ChannelState>(channel).await.expect("get").expect("stored");
            assert_eq!(read.history().digest(), fresh.history().digest(), "its history whole");
        }
        store.delete_channel(channel).await.expect("deleted");
    }
}

/// The index of the work under way (issue 388): a channel is listed while
/// an agent's state stored in it has work under way, once however many
/// agents have; it leaves the list with the put that ends the last one's
/// work, and with the agent's or the channel's state deleted.
async fn work_under_way_is_indexed(store: &dyn StateStore) {
    let (agent, other_agent) = (AgentId::new(), AgentId::new());
    let channel = ChannelId::new();
    let other_channel = ChannelId::new();
    let waiting_channel = ChannelId::new();
    let listed = async || {
        store
            .under_way(AgentChannelState::KIND)
            .await
            .expect("listed")
            .into_iter()
            .collect::<HashSet<_>>()
    };
    assert!(listed().await.is_empty(), "nothing stored, nothing under way");

    let in_turn = |course: Course| {
        let mut state = AgentChannelState::default();
        state.threads.entry(ThreadId::default()).or_default().turn =
            Some(TurnState { course, ..TurnState::default() });
        state
    };
    let waiting =
        || in_tools(vec![ToolCallState::pending(make_tool_call("ask"), Approval::default(), None)]);
    // Cut off while a call runs: under way, not waiting (issue 20).
    let running = make_running_call("run");
    let mut planning = in_turn(Course::default());
    store.put((agent, channel), &mut planning).await.expect("put");
    store.put((other_agent, channel), &mut planning).await.expect("put");
    store.put((agent, other_channel), &mut in_turn(in_tools(vec![running]))).await.expect("put");
    store.put((agent, waiting_channel), &mut in_turn(waiting())).await.expect("put");
    store
        .put((other_agent, waiting_channel), &mut AgentChannelState::default())
        .await
        .expect("put");
    assert_eq!(
        listed().await,
        HashSet::from([channel, other_channel]),
        "each channel with work under way once, none that waits or idles"
    );
    store.put((agent, channel), &mut planning).await.expect("put");
    assert_eq!(
        listed().await,
        HashSet::from([channel, other_channel]),
        "a put that goes on with the work keeps it listed"
    );

    store.put((agent, channel), &mut AgentChannelState::default()).await.expect("put");
    assert_eq!(
        listed().await,
        HashSet::from([channel, other_channel]),
        "another agent's work in the channel is still under way"
    );
    store.put((other_agent, channel), &mut in_turn(waiting())).await.expect("put");
    assert_eq!(listed().await, HashSet::from([other_channel]), "the last one's work ended");

    store.delete_held_by(ActorId::Agent(agent)).await.expect("delete agent states");
    assert!(listed().await.is_empty(), "the agent's work goes with its state");
    store.put((other_agent, channel), &mut planning).await.expect("put");
    store.delete_channel(channel).await.expect("delete channel state");
    assert!(listed().await.is_empty(), "the channel's work goes with its state");
}
/// A history's item as a test compares it: its message's id and how it
/// stands, or what else it is.
fn standing(item: &ActorEvent) -> String {
    match item.said() {
        Some(message) => format!(
            "{} {:?} {:?} {:?}",
            message.id,
            message.content,
            message.revoked.is_some(),
            message.classification
        ),
        None => format!("{item:?}"),
    }
}

/// Every page of `key` from `from` on, read backwards from the end and put
/// together, oldest first.
async fn all_pages(
    histories: &dyn HistoryStore,
    key: ChannelId,
    from: Position,
    limit: usize,
) -> Vec<String> {
    let mut pages = Vec::new();
    let mut before = None;
    loop {
        let page =
            histories.page(key, &Reader::Channel, from, before, limit, None).await.expect("a page");
        assert!(page.items.len() <= limit, "no more than asked for");
        pages.push(page.events().map(standing).collect::<Vec<_>>());
        match page.earlier {
            Some(earlier) => before = Some(earlier),
            None => break,
        }
    }
    pages.into_iter().rev().flatten().collect()
}

/// A put sent again - by a holder that did not learn its first one had succeeded - changes
/// nothing (issue 657): its history's nodes, the items and the attendance folded of them - a
/// change folded in once, a join taken in once -, and its values kept by digest are taken in once.
async fn a_put_sent_again_changes_nothing(
    states: &dyn StateStore,
    histories: &dyn HistoryStore,
    transcripts: &dyn TranscriptStore,
) {
    use caelumora_domain::history::testing::joined;
    use caelumora_domain::message::testing::{id, make_message};
    let channel = ChannelId::new();
    let context = context_in(channel);
    let alice = ActorId::User(UserId::new());
    let mut state = ChannelState::new(channel);
    state.push(&context, make_message(id(1)));
    states.put(channel, &mut state).await.expect("put");
    state.enter(Recorded::new(joined(alice), alice, Audience::Everybody, &context));
    let corrected = Message { content: Some("corrected".to_string()), ..make_message(id(1)) };
    assert!(state.with_history(|history| history.modify(&context, corrected)));
    state.push(&context, make_message(id(2)));
    let mut sent_again = state.clone();
    states.put(channel, &mut state).await.expect("put");
    states.put(channel, &mut sent_again).await.expect("sent again");
    let page = histories.page(channel, &Reader::Channel, Position::START, None, 10, None).await;
    let items: Vec<_> = page
        .unwrap()
        .items
        .iter()
        .filter_map(|item| item.context.position)
        .map(Position::get)
        .collect();
    assert_eq!(items, [0, 1, 3], "every item once: the message, the join, the next message");
    let entries = histories.entries(channel, &Reader::Channel, Position::START..Position::MAX);
    assert_eq!(entries.await.unwrap().len(), 4, "every node once");
    let said = histories.said(channel, &Reader::Channel, id(1)).await.unwrap();
    let content = said.and_then(|(_, item)| item.event().said().and_then(|m| m.content.clone()));
    assert_eq!(content.as_deref(), Some("corrected"), "the change folded in");
    let attended = histories.attendance(channel, alice).await.unwrap();
    assert_eq!(attended.len(), 1, "the join taken in once: {attended:?}");
    let stored = states.get::<ChannelState>(channel).await.unwrap().expect("stored");
    assert_eq!(stored.history().digest(), state.history().digest(), "the history as it was put");

    let agent = AgentId::new();
    let mut given = AgentChannelState::default();
    let text =
        given.record.keep_prompt(MessageRole::System, "told".to_string(), PromptAt::Start, None);
    let mut given_again = given.clone();
    states.put((agent, channel), &mut given).await.expect("put");
    states.put((agent, channel), &mut given_again).await.expect("sent again");
    let read = transcripts.kept(agent, channel, AgentChannelState::PROMPTS, &[text.text]).await;
    assert_eq!(read.unwrap().into_values().collect::<Vec<_>>(), ["told"], "kept once");
}

/// Issue 652: a page of what is heard (`Filter::heard`, by which what is new is counted) keeps a
/// message heard by a call or by a result alone, as its operation declared them, and leaves out
/// one whose call is work - as a backend judges it, without a second look in memory.
async fn heard_calls_are_found_in_a_history(states: &dyn StateStore, histories: &dyn HistoryStore) {
    use caelumora_domain::message::testing::id;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    let channel = ChannelId::new();
    let context = context_in(channel);
    let heard = ToolCall { heard: true, ..make_tool_call("run_command") };
    let result =
        ToolCallResult::of(&heard, ToolResultStatus::Ok, "done".to_string(), Default::default());
    let called = Message { content: None, tool_calls: vec![heard], ..make_message(id(1)) };
    let answered = Message {
        role: MessageRole::Tool,
        content: None,
        tool_results: vec![result],
        ..make_message(id(2))
    };
    let work = Message {
        content: None,
        tool_calls: vec![make_tool_call("recall")],
        ..make_message(id(3))
    };
    let mut state = ChannelState::new(channel);
    for message in [called, answered, work] {
        state.push(&context, message);
    }
    states.put(channel, &mut state).await.expect("put");
    let heard = Filter::heard();
    let page = histories.page(channel, &Reader::Channel, Position::START, None, 10, Some(&heard));
    let kept: Vec<_> = page.await.unwrap().events().map(|e| e.said().map(|m| m.id)).collect();
    assert_eq!(kept, [Some(id(1)), Some(id(2))], "the heard call and the heard result alone");
}

/// Issue 690: what a message declines - the questions it names (`Message::declines`) - comes back
/// with it from the history, as the agent that asked hears it after a restart.
async fn what_a_message_declines_is_kept(states: &dyn StateStore, histories: &dyn HistoryStore) {
    use caelumora_domain::inquiry::InquiryId;
    use caelumora_domain::message::testing::id;
    let channel = ChannelId::new();
    let context = context_in(channel);
    let declined = InquiryId::new();
    let mut state = ChannelState::new(channel);
    state.push(&context, Message { declines: vec![declined], ..make_message(id(1)) });
    state.push(&context, make_message(id(2)));
    states.put(channel, &mut state).await.expect("put");
    let declines = |at| async move {
        let said = histories.said(channel, &Reader::Channel, at).await.unwrap();
        said.and_then(|(_, item)| item.event().said().map(|m| m.declines.clone()))
    };
    assert_eq!(declines(id(1)).await, Some(vec![declined]), "named, kept");
    assert_eq!(declines(id(2)).await, Some(Vec::new()), "naming none");
}

/// The histories a store keeps with the states (issue 379): written by the
/// puts, read as they stand, in pages, by message, by position; the items
/// derived from the chain, after changes, after a fitting, after a rebuild;
/// loaded from where a state holds its history; read for a reader (issue
/// 417); deleted with the channel's state. More entries than a segment of
/// the JSON store holds.
#[expect(clippy::too_many_lines, reason = "to be simplified; older than the lint (issue 452)")]
async fn history_store_behaves(states: &dyn StateStore, histories: &dyn HistoryStore) {
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::message::testing::{id, make_message};
    let (channel, agent) = (ChannelId::new(), AgentId::new());
    let context = context_in(channel);
    let key = channel;
    assert!(
        histories
            .page(key, &Reader::Channel, Position::START, None, 10, None)
            .await
            .unwrap()
            .items
            .is_empty(),
        "no history yet"
    );
    assert!(histories.said(key, &Reader::Channel, id(1)).await.unwrap().is_none());

    let mut state = ChannelState::new(channel);
    for n in 1..=300 {
        state.push(&context, make_message(id(n)));
    }
    // A message carrying a heard call described (issues 587, 652), as a person's own call is.
    let described = ToolCall {
        description: Some("Run in the workspace:\nls -la".to_string()),
        heard: true,
        ..make_tool_call("run_command")
    };
    state.push(&context, Message { tool_calls: vec![described], ..make_message(id(301)) });
    states.put(channel, &mut state).await.expect("put");
    assert!(state.history().changes().is_none(), "the history is marked stored");
    for n in 302..=600 {
        state.push(&context, make_message(id(n)));
    }
    let changed = Message { content: Some("changed".to_string()), ..make_message(id(1)) };
    state.with_history(|history| history.modify(&context, changed));
    assert!(state.with_history(|history| history.revoke(&context, id(300), Utc::now())));
    let public = Classification::general(Confidentiality::Public);
    state.with_history(|history| history.fit_into(&context, &public));
    assert!(state.with_history(|history| history.reclassify(&context, id(599), public)));
    states.put(channel, &mut state).await.expect("put what changed");
    let expected: Vec<String> = items_of(state.history()).iter().map(standing).collect();

    assert_eq!(
        all_pages(histories, key, Position::START, 70).await,
        expected,
        "the items as they stand, page by page"
    );
    let last = histories.page(key, &Reader::Channel, Position::START, None, 3, None).await.unwrap();
    assert_eq!(
        (last.events().map(standing).collect::<Vec<_>>(), last.earlier),
        (expected[597..].to_vec(), Some(Position::new(597)))
    );
    let from_middle = all_pages(histories, key, Position::new(250), 100).await;
    assert_eq!(from_middle, expected[250..].to_vec(), "none before where a view begins");
    let (at, first) = histories.said(key, &Reader::Channel, id(1)).await.unwrap().expect("said");
    assert_eq!(
        (at, first.event().said().and_then(|m| m.content.as_deref())),
        (Position::START, Some("changed")),
        "as it stands, where it was said"
    );
    assert_eq!(first.thread(), Some(context.thread_id), "with the thread it was said in");
    assert!(histories
        .said(key, &Reader::Channel, id(300))
        .await
        .unwrap()
        .is_some_and(|(_, item)| item.event().said().is_some_and(|m| m.revoked.is_some())));
    assert_eq!(
        histories.page(key, &Reader::Channel, Position::START, None, 1, None).await.unwrap().digest,
        state.history().digest(),
        "read from the history as it is"
    );
    let entries =
        histories.entries(key, &Reader::Channel, Position::new(598)..Position::MAX).await.unwrap();
    assert_eq!(
        entries.iter().map(|node| node.seq.get()).collect::<Vec<_>>(),
        state.history().from(Position::new(598)).map(|node| node.seq.get()).collect::<Vec<_>>(),
        "the chain itself from a position on"
    );
    let between = histories
        .entries(key, &Reader::Channel, Position::new(250)..Position::new(253))
        .await
        .unwrap();
    assert_eq!(
        between.iter().map(|node| node.seq.get()).collect::<Vec<_>>(),
        [250, 251, 252],
        "and up to where a range ends"
    );
    assert!(histories
        .entries(key, &Reader::Channel, Position::new(10_000)..Position::MAX)
        .await
        .unwrap()
        .is_empty());

    let changed_or_revoked = Filter::Or(vec![
        Filter::containing("changed"),
        Filter::all_of([Filter::said(), Filter::negated(Filter::written())]),
    ]);
    let kept = histories
        .page(key, &Reader::Channel, Position::START, None, 5, Some(&changed_or_revoked))
        .await
        .unwrap();
    assert_eq!(
        (kept.items.len(), kept.earlier),
        (2, None),
        "a page of those kept, read back as far as there are any"
    );
    let called = Filter::with_a_heard_call_containing("LS -la");
    let kept = histories
        .page(key, &Reader::Channel, Position::START, None, 5, Some(&called))
        .await
        .unwrap();
    assert_eq!(
        kept.events().map(|event| event.said().map(|m| m.id)).collect::<Vec<_>>(),
        [Some(id(301))],
        "a heard call by what its description says, as words are compared"
    );

    histories.rebuild(key).await.expect("rebuild");
    assert_eq!(
        all_pages(histories, key, Position::START, 200).await,
        expected,
        "the items derived anew are the same"
    );

    let loaded = states.get::<ChannelState>(channel).await.expect("get").expect("stored");
    assert_eq!(
        (loaded.history().digest(), loaded.history().end().get(), loaded.history().base().get()),
        (state.history().digest(), state.history().end().get(), 0),
        "the history comes back whole"
    );
    state.history_from = Position::new(590);
    states.put(channel, &mut state).await.expect("put where the window begins");
    let loaded = states.get::<ChannelState>(channel).await.expect("get").expect("stored");
    assert_eq!(
        (loaded.history().base().get(), loaded.history().end().get(), loaded.history().digest()),
        (590, state.history().end().get(), state.history().digest()),
        "from where the state holds it"
    );
    let mut going_on = loaded;
    going_on.push(&context, make_message(id(601)));
    states.put(channel, &mut going_on).await.expect("appended to what was loaded in part");
    assert_eq!(
        histories.said(key, &Reader::Channel, id(601)).await.unwrap().map(|(at, _)| at),
        Some(state.history().end())
    );

    // Read for a reader (issue 417): what went to them and what they sent,
    // the latter in full; what went to every participant for whoever was one
    // then, and for an outsider. Both users are given all of it as they join.
    let user = ActorId::User(UserId::new());
    let other = ActorId::User(UserId::new());
    let stranger = ActorId::User(UserId::new());
    let speaker = ActorId::Agent(agent);
    let hidden = ToolCall {
        id: Some("1".to_string()),
        arguments: serde_json::json!({}),
        visibility: CallVisibility::HIDDEN,
        ..make_tool_call("look")
    };
    let answer = Message {
        sender_id: speaker,
        role: MessageRole::Assistant,
        content: Some("found it".to_string()),
        tool_calls: vec![hidden.clone()],
        ..make_message(id(602))
    };
    let mut more = states.get::<ChannelState>(channel).await.expect("get").expect("stored");
    for participant in [user, other] {
        more.enter(Recorded::new(
            ActorEvent::HistoryShared {
                participant,
                from: Position::new(0),
                by: speaker,
                by_name: String::new(),
            },
            ActorId::System,
            Audience::Everybody,
            &context,
        ));
        more.enter(Recorded::new(
            ActorEvent::ParticipantJoined { participant, name: String::new(), into_channel: false },
            speaker,
            Audience::Everybody,
            &context,
        ));
    }
    more.enter(Recorded::new(
        ActorEvent::CompleteMessageGenerated(answer),
        speaker,
        Audience::Everybody,
        &context,
    ));
    more.enter(Recorded::new(
        ActorEvent::CompleteMessageGenerated(Message {
            sender_id: ActorId::System,
            ..make_message(id(603))
        }),
        ActorId::System,
        Audience::Only(vec![user]),
        &context,
    ));
    states.put(channel, &mut more).await.expect("put");
    let calls = |said: Option<(Position, Recorded)>| {
        said.and_then(|(_, item)| item.event().said().map(|m| m.tool_calls.len()))
    };
    assert_eq!(
        calls(
            histories
                .said(key, &Reader::participant(speaker, Takes::Threads), id(602))
                .await
                .unwrap()
        ),
        Some(1),
        "its sender reads it in full"
    );
    assert_eq!(
        calls(
            histories.said(key, &Reader::participant(user, Takes::Channel), id(602)).await.unwrap()
        ),
        Some(0),
        "everyone else as it was published"
    );
    assert_eq!(calls(histories.said(key, &Reader::Outsider, id(602)).await.unwrap()), Some(0));
    assert!(
        histories
            .said(key, &Reader::participant(user, Takes::Channel), id(603))
            .await
            .unwrap()
            .is_some(),
        "what went to them alone"
    );
    assert!(
        histories
            .said(key, &Reader::participant(other, Takes::Channel), id(603))
            .await
            .unwrap()
            .is_none(),
        "not to another"
    );
    assert!(
        histories.said(key, &Reader::Outsider, id(603)).await.unwrap().is_none(),
        "nor to an outsider"
    );
    assert!(
        histories
            .said(key, &Reader::participant(stranger, Takes::Channel), id(602))
            .await
            .unwrap()
            .is_none(),
        "nothing that went to every participant to who never was one"
    );
    assert_eq!(
        histories.attendance(key, other).await.unwrap(),
        vec![Attended { thread: context.thread_id, range: EVERY_POSITION }],
        "a participant from what was shared, and still"
    );
    assert!(histories.attendance(key, stranger).await.unwrap().is_empty());
    let attending = histories.attending(key).await.unwrap();
    assert_eq!(
        attending.get(&other),
        Some(&BTreeSet::from([context.thread_id])),
        "taking part now, and where"
    );
    assert!(!attending.contains_key(&stranger), "never was one");
    let last = |page: HistoryPage| {
        page.events().filter_map(ActorEvent::said).map(|m| m.id).collect::<Vec<_>>()
    };
    assert_eq!(
        last(
            histories
                .page(
                    key,
                    &Reader::participant(user, Takes::Channel),
                    Position::START,
                    None,
                    2,
                    None
                )
                .await
                .unwrap()
        ),
        [id(602), id(603)]
    );
    // Newest first, what they see: the answer, their join and share, the other's join, 601.
    assert_eq!(
        last(
            histories
                .page(
                    key,
                    &Reader::participant(other, Takes::Channel),
                    Position::START,
                    None,
                    5,
                    None
                )
                .await
                .unwrap()
        ),
        [id(601), id(602)],
        "a page is filled with what they may see"
    );
    let seen = histories
        .entries(
            key,
            &Reader::participant(other, Takes::Channel),
            Position::new(600)..Position::MAX,
        )
        .await
        .unwrap();
    assert_eq!(
        seen.iter().filter_map(|node| node.entry.event().said()).map(|m| m.id).collect::<Vec<_>>(),
        [id(601), id(602)],
        "and so is the chain"
    );

    // Issue 223: what was recorded of an envelope is read with its head - and with the thread it
    // happened in (issue 557) -, and the answer of a turn from the messages said before its end -
    // those of the turn that are not internal, as the reader may see them, back to the turn
    // before, also over more than a segment of the JSON store.
    let (earlier, turn) = (TurnId::new(), TurnId::new());
    let thread = ThreadId::new();
    let by_speaker = |n: u128, turn_id: TurnId, internal: bool| Message {
        sender_id: speaker,
        role: MessageRole::Assistant,
        content: Some(format!("{n}")),
        turn_id: Some(turn_id),
        internal,
        tool_calls: vec![hidden.clone()],
        ..make_message(id(n))
    };
    let sent = |event: ActorEvent| {
        Envelope::new(
            EventContext {
                thread_id: thread,
                sender_id: speaker,
                initiator_id: user,
                agent_hops: 2,
                ..context.clone()
            },
            event,
        )
    };
    let mut turns = states.get::<ChannelState>(channel).await.expect("get").expect("stored");
    let record = |history: &mut History, event: ActorEvent| {
        assert!(history
            .enter(Recorded::of(&sent(event), speaker, Audience::Everybody).expect("recorded")))
    };
    let first = turns.history().end();
    turns.with_history(|history| {
        record(history, ActorEvent::CompleteMessageGenerated(by_speaker(700, earlier, false)))
    });
    turns.with_history(|history| {
        record(
            history,
            ActorEvent::TurnFinished { turn_id: earlier, messages: Vec::new(), deferred: false },
        )
    });
    turns.with_history(|history| {
        record(history, ActorEvent::CompleteMessageGenerated(by_speaker(701, turn, false)))
    });
    turns.with_history(|history| {
        record(history, ActorEvent::CompleteMessageGenerated(by_speaker(702, turn, true)))
    });
    for n in 0..300 {
        turns.push(&context, Message { sender_id: user, ..make_message(id(800 + n)) });
    }
    turns.with_history(|history| {
        record(history, ActorEvent::CompleteMessageGenerated(by_speaker(703, turn, false)))
    });
    let ended = turns.history().end();
    turns.with_history(|history| {
        record(
            history,
            ActorEvent::TurnFinished { turn_id: turn, messages: Vec::new(), deferred: false },
        )
    });
    states.put(channel, &mut turns).await.expect("put");
    let head = histories
        .entries(key, &Reader::participant(user, Takes::Channel), first..first.next())
        .await
        .unwrap();
    assert_eq!(
        head.first().map(|node| {
            let context = &node.entry.envelope.context;
            (context.thread_id, context.initiator_id, context.agent_hops)
        }),
        Some((thread, user, 2)),
        "with the context it came in"
    );
    let answer =
        histories.answer(key, &Reader::participant(user, Takes::Channel), ended).await.unwrap();
    assert_eq!(
        answer.iter().map(|m| (m.id, m.tool_calls.len())).collect::<Vec<_>>(),
        [(id(701), 0), (id(703), 0)],
        "the turn's, not internal, as published"
    );
    let of_sender =
        histories.answer(key, &Reader::participant(speaker, Takes::Threads), ended).await.unwrap();
    assert_eq!(
        of_sender.iter().map(|m| m.tool_calls.len()).collect::<Vec<_>>(),
        [1, 1],
        "its sender reads it in full"
    );
    assert_eq!(
        histories
            .answer(key, &Reader::participant(user, Takes::Channel), first.next())
            .await
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        [id(700)],
        "the turn before"
    );
    assert!(
        histories
            .answer(key, &Reader::participant(user, Takes::Channel), first)
            .await
            .unwrap()
            .is_empty(),
        "no turn ends there"
    );
    assert!(
        histories
            .answer(key, &Reader::participant(user, Takes::Channel), Position::new(100_000))
            .await
            .unwrap()
            .is_empty(),
        "nothing there"
    );

    // Issue 557: an agent is read what happened in the thread it took part in and in the whole
    // channel, and nothing of another thread - in a page as in the chain an inbox catches up with.
    let listener = ActorId::Agent(AgentId::new());
    let (its, another) = (ThreadId::new(), ThreadId::new());
    let in_thread = |thread, sender, event| {
        let context = EventContext { thread_id: thread, ..context.clone() };
        let context = EventContext { sender_id: sender, initiator_id: sender, ..context };
        Recorded::of(&Envelope::new(context, event), sender, Audience::Everybody).expect("recorded")
    };
    let heard = |n| {
        ActorEvent::CompleteMessageGenerated(Message { sender_id: user, ..make_message(id(n)) })
    };
    let mut threads = states.get::<ChannelState>(channel).await.expect("get").expect("stored");
    let from = threads.history().end();
    let joined = ActorEvent::ParticipantJoined {
        participant: listener,
        name: String::new(),
        into_channel: false,
    };
    threads.enter(in_thread(its, speaker, joined));
    threads.enter(in_thread(its, user, heard(900)));
    threads.enter(in_thread(another, user, heard(901)));
    let origin = ThreadOrigin { thread: its, message: id(900) };
    let opened = ActorEvent::ThreadOpened { thread: ThreadId::new(), origin };
    threads.enter(in_thread(its, user, opened));
    states.put(channel, &mut threads).await.expect("put");
    let as_listener = Reader::participant(listener, Takes::Threads);
    let page = histories.page(key, &as_listener, from, None, 10, None).await.unwrap();
    let paged: Vec<_> = page.events().filter_map(ActorEvent::said).map(|m| m.id).collect();
    assert_eq!(paged, [id(900)], "a page: what happened in its thread, nothing of another");
    let caught_up = histories.entries(key, &as_listener, from..threads.history().end()).await;
    let caught_up: Vec<_> = caught_up
        .unwrap()
        .iter()
        .filter_map(|node| node.entry.event().said().map(|m| m.id))
        .collect();
    assert_eq!(caught_up, [id(900)], "the chain: what happened in its thread, nothing of another");
    // Issue 595: an item of a page says the thread it happened in, none of the whole channel.
    let page = histories.page(key, &Reader::Channel, from, None, 10, None).await.unwrap();
    let paged: Vec<_> = page.items.iter().map(Envelope::thread).collect();
    assert_eq!(paged, [Some(its), Some(its), Some(another), None], "each item's thread");

    // Issue 659: a participant's membership, identified by the join that began it, until it leaves,
    // as the attendance the state is loaded with says - by its writer and beside it - and the
    // history's.
    let memberships = async || {
        let loaded = states.get::<ChannelState>(channel).await.unwrap().expect("stored");
        let read = states.get_document::<ChannelState>(channel).await.unwrap().expect("stored");
        let beside = read.attendance().memberships(listener);
        assert_eq!(loaded.attendance().memberships(listener), beside, "read beside the writer");
        let attended = histories.attendance(key, listener).await.unwrap();
        assert_eq!(loaded.attendance().of_participant(listener), attended, "as the history's");
        beside
    };
    assert_eq!(memberships().await, BTreeMap::from([(its, from)]), "begun by its join there");
    let left = ActorEvent::ParticipantLeft {
        participant: listener,
        name: String::new(),
        until: threads.history().end(),
        out_of_channel: true,
    };
    threads.enter(in_thread(its, speaker, left));
    states.put(channel, &mut threads).await.expect("put");
    assert!(memberships().await.is_empty(), "ended by its leave");

    states.delete_channel(channel).await.expect("delete");
    assert!(
        histories
            .page(key, &Reader::Channel, Position::START, None, 10, None)
            .await
            .unwrap()
            .items
            .is_empty(),
        "the channel's history is gone with its state"
    );
}

/// A transcript kept apart from its state (issue 380): written by the put,
/// loaded from where the state holds it, every branch read by the
/// `TranscriptStore` - a path to a digest, a message as it stands on its
/// branch, which messages it holds -, nodes sent again taken in once, a
/// digest there twice, and gone with the state.
async fn transcript_store_behaves(states: &dyn StateStore, transcripts: &dyn TranscriptStore) {
    use caelumora_domain::message::testing::{id, make_message};
    let (channel, agent) = (ChannelId::new(), AgentId::new());
    let seqs = |path: Option<Vec<Node<TranscriptEntry>>>| {
        path.map(|path| path.iter().map(|node| node.seq.get()).collect::<Vec<_>>())
    };
    assert!(
        transcripts.path(agent, channel, digest::prompt("nothing")).await.unwrap().is_none(),
        "no transcript yet"
    );
    assert!(transcripts.message(agent, channel, id(1)).await.unwrap().is_none());

    let mut state = AgentChannelState::default();
    for n in 1..=300 {
        state.record.transcript.push(ThreadId::default(), make_message(id(n)));
    }
    let changed = Message { content: Some("changed".to_string()), ..make_message(id(1)) };
    let modified = TranscriptEntry::Modified { message: changed };
    state.record.transcript.record_change(ThreadId::default(), modified);
    let first = state.record.transcript.start_anew(ThreadId::default()).expect("a branch");
    state.record.transcript.push(ThreadId::default(), make_message(id(301)));
    let mut sent_again = state.clone();
    states.put((agent, channel), &mut state).await.expect("put");
    assert!(state.record.transcript.changes().is_none(), "the transcript is marked stored");
    // A holder that did not learn its put had succeeded sends the same nodes
    // again: they are there already, and stay as they are (issue 394).
    states.put((agent, channel), &mut sent_again).await.expect("sent again");
    let kept =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert_eq!(
        (kept.record.transcript.end(), kept.record.transcript.digest(ThreadId::default())),
        (state.record.transcript.end(), state.record.transcript.digest(ThreadId::default())),
        "nothing taken in twice"
    );

    let expected = seqs(
        state.record.transcript.prefix(&first).map(|path| path.into_iter().cloned().collect()),
    );
    assert_eq!(
        seqs(transcripts.path(agent, channel, first).await.unwrap()),
        expected,
        "the path to a digest on an older branch"
    );
    assert_eq!(
        seqs(
            transcripts
                .path(agent, channel, state.record.transcript.digest(ThreadId::default()).unwrap())
                .await
                .unwrap()
        ),
        Some(vec![301]),
        "on the branch of the thread"
    );
    assert_eq!(
        transcripts.message(agent, channel, id(1)).await.unwrap().and_then(|m| m.content),
        Some("changed".to_string()),
        "as it stands on its branch"
    );
    assert!(transcripts.message(agent, channel, id(999)).await.unwrap().is_none());
    let held = transcripts.in_transcript(agent, channel, &[id(1), id(301), id(999)]).await.unwrap();
    assert_eq!(held, [id(1), id(301)].into_iter().collect(), "which it holds, on whichever branch");

    let loaded =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert_eq!(
        (
            loaded.record.transcript.digest(ThreadId::default()),
            loaded.record.transcript.end().get()
        ),
        (state.record.transcript.digest(ThreadId::default()), state.record.transcript.end().get()),
        "the transcript comes back whole"
    );

    // What no head reaches is not loaded: a root given again is added a second time.
    let end = state.record.transcript.end();
    state.record.transcript.start_anew(ThreadId::default());
    states.put((agent, channel), &mut state).await.expect("put begun anew");
    let mut window =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert_eq!(
        (window.record.transcript.end(), window.record.transcript.digest(ThreadId::default())),
        (end, None),
        "nothing its heads reach, and where the next entry goes"
    );
    let root = state
        .record
        .transcript
        .prefix(&first)
        .and_then(|path| path.first().map(|node| node.digest))
        .expect("a root");
    window.record.transcript.push(ThreadId::default(), make_message(id(1)));
    assert_eq!(window.record.transcript.digest(ThreadId::default()), Some(root), "the same digest");
    states.put((agent, channel), &mut window).await.expect("a digest there twice");
    assert_eq!(
        seqs(transcripts.path(agent, channel, root).await.unwrap()),
        Some(vec![end.get()]),
        "the newest"
    );

    transcripts_go_with_their_states(states, transcripts, agent, channel, root).await;
}

/// A transcript with a branch for every thread (issue 602): the head of each written with the
/// put and its branch loaded back from it, read back however far the others went on, and what no
/// head reaches loaded with none.
async fn transcripts_keep_a_branch_per_thread(states: &dyn StateStore) {
    use caelumora_domain::message::testing::{id, make_message};
    let (channel, agent) = (ChannelId::new(), AgentId::new());
    let (line, side) = (ThreadId::line(channel), ThreadId::new());
    let mut state = AgentChannelState::default();
    state.record.transcript.push(line, make_message(id(1)));
    state.record.transcript.push(side, make_message(id(1)));
    state.record.transcript.push(side, make_message(id(2)));
    for n in 3..=600 {
        state.record.transcript.push(line, make_message(id(n)));
    }
    let left = state.record.transcript.start_anew(side).expect("what it held");
    state.record.transcript.push(side, make_message(id(601)));
    states.put((agent, channel), &mut state).await.expect("put");

    let loaded =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    let ids = |state: &AgentChannelState, thread| {
        state.record.transcript.messages(thread).iter().map(|m| m.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(&loaded, line), ids(&state, line), "the branch of the line, whole");
    assert_eq!(ids(&loaded, side), [id(601)], "the other's from its root on");
    assert_eq!(
        loaded.record.transcript.end(),
        state.record.transcript.end(),
        "and where the next goes"
    );
    assert!(loaded.record.transcript.prefix(&left).is_none(), "what no head reaches is not loaded");

    let mut going_on = loaded;
    going_on.record.transcript.push(side, make_message(id(602)));
    states.put((agent, channel), &mut going_on).await.expect("put");
    let again =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert_eq!(ids(&again, side), [id(601), id(602)], "a head moved on is written with the put");
    assert_eq!(ids(&again, line), ids(&state, line), "the other's stays where it was");
}

/// The transcript of `agent` in `channel`, which holds the entry `root`: gone with the channel's
/// state, and with the agent's states.
async fn transcripts_go_with_their_states(
    states: &dyn StateStore,
    transcripts: &dyn TranscriptStore,
    agent: AgentId,
    channel: ChannelId,
    root: Digest,
) {
    use caelumora_domain::message::testing::{id, make_message};
    let mut other = AgentChannelState::default();
    other.record.transcript.push(ThreadId::default(), make_message(id(1)));
    states.put((agent, ChannelId::new()), &mut other).await.expect("put");
    states.delete_channel(channel).await.expect("delete");
    assert!(
        transcripts.path(agent, channel, root).await.unwrap().is_none(),
        "gone with the channel's state"
    );
    states.put((agent, channel), &mut AgentChannelState::default()).await.expect("put");
    let mut again = AgentChannelState::default();
    again.record.transcript.push(ThreadId::default(), make_message(id(2)));
    states.put((agent, channel), &mut again).await.expect("put");
    states.delete_held_by(ActorId::Agent(agent)).await.expect("delete");
    assert!(
        transcripts.in_transcript(agent, channel, &[id(2)]).await.unwrap().is_empty(),
        "and with the agent"
    );
}

/// A turn under way in `thread` of `state`, offered `sets` and given the prompt parts `prompts`,
/// as an agent begins one: what names its prompt texts and its offer for a store to keep.
fn begun(
    state: &mut AgentChannelState,
    thread: ThreadId,
    sets: Vec<ToolSet>,
    prompts: Vec<PromptRef>,
) {
    let mut work = Work::new(
        EventContext::default(),
        None,
        Classification::CHANNEL_DEFAULT,
        Default::default(),
    );
    work.context.frame.tools = state.record.keep_offer(sets);
    work.context.frame.prompts = prompts;
    state.threads.entry(thread).or_default().turn =
        Some(TurnState { work, ..TurnState::default() });
}

/// The prompt texts and the tool sets an agent's model was given (issue
/// 383), and the frames of its contexts (issue 426): written by the put of
/// its state, apart from its document, each once by its digest - written
/// again as the same -, read by digest; a state loaded holds the texts and
/// sets its turns under way name, in every thread, none between turns, and
/// no frame; gone with the state.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn given_store_behaves(states: &dyn StateStore, transcripts: &dyn TranscriptStore) {
    let (channel, agent) = (ChannelId::new(), AgentId::new());
    let sets = vec![ToolSet::new("calc", "calculates", Vec::new())];
    let offer = digest::tool_sets(&sets);
    let mut state = AgentChannelState::default();
    let before =
        state.record.keep_prompt(MessageRole::System, "before".to_string(), PromptAt::Start, None);
    states.put((agent, channel), &mut state).await.expect("put");
    assert!(state.record.prompts().changes().is_empty(), "the texts are marked stored");

    let system =
        state.record.keep_prompt(MessageRole::System, "system".to_string(), PromptAt::Start, None);
    begun(&mut state, ThreadId::default(), sets.clone(), vec![system.clone()]);
    let context = state.turn(ThreadId::default()).expect("a turn").work.context.clone();
    let frame = state.record.keep_frame(&context.frame);
    // A turn in another thread, offered tools of its own (issue 602).
    let elsewhere = ThreadId::new();
    let other_sets = vec![ToolSet::new("search", "searches", Vec::new())];
    let other_offer = digest::tool_sets(&other_sets);
    begun(&mut state, elsewhere, other_sets.clone(), Vec::new());
    states.put((agent, channel), &mut state).await.expect("put");
    assert!(state.record.offered_tools().changes().is_empty(), "the tool sets are marked stored");
    assert!(state.record.frames().changes().is_empty(), "the frames too");

    let prompts = [before.text, system.text, digest::prompt("never")];
    let read = transcripts.kept(agent, channel, AgentChannelState::PROMPTS, &prompts).await;
    let expected: BTreeMap<_, _> =
        [(before.text, "before".to_string()), (system.text, "system".to_string())]
            .into_iter()
            .collect();
    assert_eq!(read.unwrap(), expected, "those kept, by their digests");
    let offers = [offer, digest::prompt("never")];
    assert_eq!(
        transcripts.kept(agent, channel, AgentChannelState::OFFERED_TOOLS, &offers).await.unwrap(),
        BTreeMap::from([(offer, sets.clone())])
    );
    assert!(
        transcripts
            .kept(agent, channel, AgentChannelState::OFFERED_TOOLS, &[system.text])
            .await
            .unwrap()
            .is_empty(),
        "each by its kind"
    );
    let misread = KeptKind::<Vec<ToolSet>>::new(AgentChannelState::PROMPTS.name());
    let read = transcripts.kept(agent, channel, misread, &[system.text]).await;
    assert!(matches!(read, Err(StoreError::Unreadable { .. })), "not read as what it is not");
    assert_eq!(
        transcripts.kept(agent, channel, AgentChannelState::FRAMES, &[frame]).await.unwrap(),
        BTreeMap::from([(frame, context.frame.clone())])
    );
    assert_eq!(
        transcripts.context(agent, channel, context.transcript, frame).await.unwrap(),
        Some(context.clone()),
        "a message's context, whole"
    );
    assert!(
        transcripts
            .context(agent, channel, context.transcript, digest::prompt("never"))
            .await
            .unwrap()
            .is_none(),
        "not without its frame"
    );

    let loaded =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert_eq!(
        loaded.record.prompts().get(&system.text).map(String::as_str),
        Some("system"),
        "what its turn under way names"
    );
    assert!(loaded.record.prompts().get(&before.text).is_none(), "and nothing else");
    assert_eq!(loaded.record.offered_tools().get(&offer), Some(&sets));
    assert_eq!(
        loaded.record.offered_tools().get(&other_offer),
        Some(&other_sets),
        "and what the turn of another thread names"
    );
    assert!(
        loaded.record.prompts().changes().is_empty()
            && loaded.record.offered_tools().changes().is_empty(),
        "nothing to write again"
    );
    assert!(loaded.record.frames().is_empty(), "no frame: the turn holds its own");

    let mut next = AgentChannelState::default();
    next.record.keep_prompt(MessageRole::System, "system".to_string(), PromptAt::Start, None);
    states
        .put((agent, channel), &mut next)
        .await
        .expect("a text kept again is written as the same");
    assert_eq!(
        transcripts
            .kept(agent, channel, AgentChannelState::PROMPTS, &[system.text])
            .await
            .unwrap()
            .get(&system.text)
            .map(String::as_str),
        Some("system")
    );
    let between =
        states.get::<AgentChannelState>((agent, channel)).await.expect("get").expect("stored");
    assert!(
        between.record.prompts().is_empty() && between.record.offered_tools().is_empty(),
        "between turns a state holds none"
    );

    states.delete_channel(channel).await.expect("delete");
    let prompts =
        transcripts.kept(agent, channel, AgentChannelState::PROMPTS, &[system.text]).await;
    assert!(prompts.unwrap().is_empty(), "gone with the channel's state");
    let frames = transcripts.kept(agent, channel, AgentChannelState::FRAMES, &[frame]).await;
    assert!(frames.unwrap().is_empty(), "the frames too");
    let elsewhere = ChannelId::new();
    let mut other = AgentChannelState::default();
    other.record.keep_prompt(MessageRole::System, "system".to_string(), PromptAt::Start, None);
    states.put((agent, elsewhere), &mut other).await.expect("put");
    states.delete_held_by(ActorId::Agent(agent)).await.expect("delete");
    let prompts =
        transcripts.kept(agent, elsewhere, AgentChannelState::PROMPTS, &[system.text]).await;
    assert!(prompts.unwrap().is_empty(), "and with the agent");
}

/// Every write is judged on the revision it was read at (issue 492), in every storage, and writes
/// the one after it: a copy never stored carries the first, and what is created is written as the
/// one after it, so that such a copy is not written in place of one created meanwhile (issue 500);
/// a write made on an outdated one is refused and leaves what was written since; what deletes,
/// restores and purges reads what it writes and goes through, each a write that counts the
/// revision up.
pub async fn writes_are_judged_on_their_revision(stores: &EntityStores) {
    let system = SecurityContext::system();
    let mut first = session();
    let never_stored = first.clone();
    assert_eq!(
        first.record().revision(),
        Revision::default(),
        "a new one carries the first revision"
    );
    stores.sessions.create(&system, &mut first).await.expect("create");
    let created = Revision::default().next();
    assert_eq!(first.record().revision(), created, "created as the one after the first");
    let stored = stores.sessions.get(&system, first.id).await.expect("get");
    assert_eq!(stored.record().revision(), created, "as it is stored");

    let mut taken = never_stored.clone();
    let conflict = stores.sessions.create(&system, &mut taken).await;
    assert!(matches!(conflict, Err(StoreError::Conflict(_))), "created once: {conflict:?}");
    assert_eq!(
        taken.record().revision(),
        Revision::default(),
        "a creation refused leaves it as it was"
    );
    let mut copy = never_stored;
    copy.name = Name::new("copy").unwrap();
    let refused = stores.sessions.update(&system, &mut copy).await;
    assert!(
        matches!(refused, Err(StoreError::Outdated { entity: "session", .. })),
        "a copy never stored is not written in place of one created meanwhile: {refused:?}"
    );
    let mut second = first.clone();

    first.name = Name::new("first").unwrap();
    stores.sessions.update(&system, &mut first).await.expect("the first write");
    assert_eq!(first.record().revision(), created.next(), "counted up by the write");
    let stored = stores.sessions.get(&system, first.id).await.expect("get");
    assert_eq!(stored.record().revision(), first.record().revision(), "as it is stored");

    second.name = Name::new("second").unwrap();
    let refused = stores.sessions.update(&system, &mut second).await;
    assert!(
        matches!(refused, Err(StoreError::Outdated { entity: "session", .. })),
        "a write on what was read before the first: {refused:?}"
    );
    assert_eq!(second.record().revision(), created, "left as it was");
    let stored = stores.sessions.get(&system, first.id).await.expect("get");
    assert_eq!(stored.name, first.name, "the first stands");

    let mark = Removal::now(system.caller_id);
    assert!(stores.sessions.delete(&system, first.id, &mark).await.expect("delete"));
    let deleted = stores.sessions.get_deleted(&system, first.id).await.expect("deleted").entity;
    assert_eq!(
        deleted.record().revision(),
        first.record().revision().next(),
        "a deletion is a write"
    );
    let restored = stores.sessions.restore(&system, first.id).await.expect("restore");
    assert_eq!(
        restored.record().revision(),
        deleted.record().revision().next(),
        "so is a restoring"
    );
    assert!(stores.sessions.delete(&system, first.id, &mark).await.expect("delete again"));
    assert!(stores.sessions.purge(&system, first.id).await.expect("purge"), "purged");
    assert!(!stores.sessions.purge(&system, first.id).await.expect("purge again"), "gone");
    let gone = stores.sessions.update(&system, &mut first).await;
    assert!(
        matches!(gone, Err(StoreError::NotFound { .. })),
        "a write of what is gone is not found, whatever its revision: {gone:?}"
    );
}

/// A storage judges a write in place of a document on the revision it was read at (issue 492), in
/// the step that writes: `replace` and `remove` at another revision are refused, `replace` of what
/// is gone as well, and `remove` of what is gone removes nothing. The storage of `backend` for a
/// kind of its own.
pub async fn storage_judges_writes_on_their_revision(backend: &dyn PersistenceBackend) {
    let storage =
        backend.documents(Session::KIND, documents::Document::read::<Session>).expect("opened");
    let outdated = |result: StoreResult<()>| matches!(result, Err(StoreError::Outdated { .. }));
    let first = session();
    let read = first.record().revision();
    storage.insert(documents::Document::of(&first).unwrap()).await.expect("insert");
    let mut changed = first.clone();
    changed.name = Name::new("changed").unwrap();
    changed.record_mut().set_revision(read.next());
    let next = documents::Document::of(&changed).unwrap();

    assert!(outdated(storage.replace(next.clone(), read.next()).await), "not at the revision read");
    storage.replace(next.clone(), read).await.expect("at the revision read");
    assert!(outdated(storage.replace(next.clone(), read).await), "nor again at the one before");
    assert!(outdated(storage.remove(next.id, read).await.map(drop)), "not removed at it either");
    assert!(storage.remove(next.id, read.next()).await.expect("remove"), "removed at its own");
    assert!(!storage.remove(next.id, read.next()).await.expect("remove again"), "gone");
    assert!(outdated(storage.replace(next, read.next()).await), "what is gone is not replaced");
}

/// A purge is begun before what lies behind an entity goes (issue 492): the entity says so, apart
/// from the mark of its deletion, no restoring takes it back from then on, and it is purged as any
/// deleted entity is. Only what was deleted is begun, once, and only by beginning it: nothing is
/// created or changed with its purge begun.
pub async fn purges_are_begun(stores: &EntityStores) {
    let system = SecurityContext::system();
    let mut begun_before = session();
    begun_before.record_mut().begin_purge();
    let created = stores.sessions.create(&system, &mut begun_before).await;
    assert!(
        matches!(created, Err(StoreError::Validation(_))),
        "nothing is created with its purge begun: {created:?}"
    );
    let mut kept = session();
    stores.sessions.create(&system, &mut kept).await.expect("create");
    let mut changed = kept.clone();
    changed.record_mut().begin_purge();
    let changed = stores.sessions.update(&system, &mut changed).await;
    assert!(matches!(changed, Err(StoreError::Validation(_))), "nor changed to be: {changed:?}");
    let begun = stores.sessions.begin_purge(&system, kept.id).await.expect("begin");
    assert!(begun.is_none(), "nothing begun of what is there");
    assert!(
        stores.sessions.begin_purge(&system, SessionId::new()).await.expect("begin").is_none(),
        "nor of what is not"
    );

    let mark = Removal::now(system.caller_id);
    assert!(stores.sessions.delete(&system, kept.id, &mark).await.expect("delete"));
    let begun =
        stores.sessions.begin_purge(&system, kept.id).await.expect("begin").expect("deleted");
    assert!(begun.record().purging(), "it says so");
    let read = stores.sessions.get_deleted(&system, kept.id).await.expect("still deleted");
    assert!(read.entity.record().purging(), "as stored");
    assert_eq!(read.removal, mark, "with the mark of its deletion as it was");
    let again = stores.sessions.begin_purge(&system, kept.id).await.expect("again").expect("there");
    assert_eq!(
        again.record().revision(),
        begun.record().revision(),
        "begun once, answered as it is"
    );
    let restored = stores.sessions.restore(&system, kept.id).await;
    assert!(
        matches!(restored, Err(StoreError::NotFound { .. })),
        "not restored once its purge is begun: {restored:?}"
    );
    assert!(stores.sessions.purge(&system, kept.id).await.expect("purge"), "purged");
    assert!(stores.sessions.get_deleted(&system, kept.id).await.is_err(), "gone");
}

/// `value` marked deleted, as only deleting may.
fn marked<T: Stored>(mut value: T) -> T {
    value.record_mut().set_deleted(Some(Removal::now(ActorId::System)));
    value
}

/// Deleting marks (issue 164): what is marked is not there for any of the
/// five operations, also not for the system, and its id stays taken;
/// nothing created or changed may carry the mark. What was deleted is
/// read, restored and purged by operations of its own.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
pub async fn deleting_marks(stores: &EntityStores) {
    let system = SecurityContext::system();
    let mut kept = session();
    stores.sessions.create(&system, &mut kept).await.expect("create");
    let mut gone = session();
    stores.sessions.create(&system, &mut gone).await.expect("create");
    assert!(stores
        .sessions
        .delete(&system, gone.id, &Removal::now(system.caller_id))
        .await
        .expect("delete"));

    let read = stores.sessions.get(&system, gone.id).await;
    assert!(
        matches!(read, Err(StoreError::NotFound { entity: "session", .. })),
        "not read, not even by the system: {read:?}"
    );
    let listed =
        stores.sessions.list(&system, &Query::all()).await.map(|page| page.items).expect("list");
    assert_eq!(listed.iter().map(|s| s.id).collect::<Vec<_>>(), [kept.id], "not listed");
    let changed = stores.sessions.update(&system, &mut gone.clone()).await;
    assert!(matches!(changed, Err(StoreError::NotFound { .. })), "not changed: {changed:?}");
    assert!(
        !stores
            .sessions
            .delete(&system, gone.id, &Removal::now(system.caller_id))
            .await
            .expect("delete"),
        "not deleted again"
    );
    let again = stores.sessions.create(&system, &mut gone).await;
    assert!(matches!(again, Err(StoreError::Conflict(_))), "its id stays taken: {again:?}");

    let created = stores.sessions.create(&system, &mut marked(session())).await;
    assert!(
        matches!(created, Err(StoreError::Validation(_))),
        "nothing is created marked: {created:?}"
    );
    let changed = stores.sessions.update(&system, &mut marked(kept.clone())).await;
    assert!(matches!(changed, Err(StoreError::Validation(_))), "nor changed to be: {changed:?}");

    // What was deleted.
    let deleted = stores.sessions.get_deleted(&system, gone.id).await.expect("read as deleted");
    assert_eq!(deleted.removal.by, system.caller_id, "by whom");
    let listed = stores
        .sessions
        .list_deleted(&system, &Query::all())
        .await
        .map(|page| page.items)
        .expect("list deleted");
    assert_eq!(
        listed.iter().map(|s| s.entity.id).collect::<Vec<_>>(),
        [gone.id],
        "only what was deleted"
    );
    assert_eq!(listed[0].removal, deleted.removal, "with its mark (issue 472)");
    assert_eq!(
        deleted.entity.record().deleted(),
        Some(&deleted.removal),
        "the one it is stored with"
    );
    let not_deleted = stores.sessions.get_deleted(&system, kept.id).await;
    assert!(
        matches!(not_deleted, Err(StoreError::NotFound { .. })),
        "what is there is not among the deleted: {not_deleted:?}"
    );

    // Restored: there again, as it was.
    let restored = stores.sessions.restore(&system, gone.id).await.expect("restore");
    assert!(restored.record().deleted().is_none(), "returned without the mark");
    assert!(stores
        .sessions
        .get(&system, gone.id)
        .await
        .expect("there again")
        .record()
        .deleted()
        .is_none());
    let again = stores.sessions.restore(&system, gone.id).await;
    assert!(
        matches!(again, Err(StoreError::NotFound { .. })),
        "only what was deleted is restored: {again:?}"
    );

    // Purged: only what was deleted, gone for good, and its id free again.
    assert!(
        !stores.sessions.purge(&system, gone.id).await.expect("purge restored"),
        "what is not marked is not purged"
    );
    assert!(stores.sessions.get(&system, gone.id).await.is_ok(), "and stays");
    assert!(stores
        .sessions
        .delete(&system, gone.id, &Removal::now(system.caller_id))
        .await
        .expect("delete"));
    assert!(stores.sessions.purge(&system, gone.id).await.expect("purge marked"));
    assert!(!stores.sessions.purge(&system, gone.id).await.expect("purge again"), "nothing left");
    assert!(stores
        .sessions
        .list_deleted(&system, &Query::all())
        .await
        .map(|page| page.items)
        .expect("list deleted")
        .is_empty());
    stores.sessions.create(&system, &mut gone).await.expect("its id is free again");

    // What went with one deletion (issue 478): told by its id, also from what went with another by
    // the same caller at the same instant.
    let one = Removal::now(system.caller_id);
    let same_instant = Removal { id: RemovalId::new(), ..one.clone() };
    let (mut with_one, mut beside) = (session(), session());
    for (session, removal) in [(&mut with_one, &one), (&mut beside, &same_instant)] {
        stores.sessions.create(&system, session).await.expect("create");
        assert!(stores.sessions.delete(&system, session.id, removal).await.expect("delete"));
    }
    let listed = stores
        .sessions
        .list_deleted_with(&system, one.id, &Query::all())
        .await
        .map(|page| page.items)
        .expect("list deleted with one");
    assert_eq!(
        listed.iter().map(|s| s.id).collect::<Vec<_>>(),
        [with_one.id],
        "what went with it alone"
    );

    let mut carol = user("carol");
    stores.users.create(&system, &mut carol).await.expect("create user");
    assert!(stores
        .users
        .delete(&system, carol.id, &Removal::now(system.caller_id))
        .await
        .expect("delete user"));
    let found = stores.users.find_by_name(&system, &scoped("carol")).await;
    assert!(matches!(found, Err(StoreError::NotFound { .. })), "not found by name: {found:?}");
}

/// The ownership policy, learning who belongs to a group from what
/// `lists_admit_what_check_decides` binds it to - for the stores that suite
/// is run on.
pub fn admitting_policy() -> (Arc<StoreMemberships>, Arc<dyn AccessPolicy>) {
    let memberships = Arc::new(StoreMemberships::new());
    let access_policy: Arc<dyn AccessPolicy> =
        Arc::new(OwnershipPolicy::with_memberships(Arc::<StoreMemberships>::clone(&memberships)));
    (memberships, access_policy)
}

/// A list hands out what `check` decides of each entity (issue 332), though
/// the storage narrows it by the policy's admission first: of folders owned
/// by a user, an agent, the system and nobody, with an entry for a user, a role, a
/// group - one that was deleted too, one with an agent - and everyone, of
/// every grant, and with entries for two roles; listed by users, by an agent as its owner and as
/// itself, by a role, by an agent limited to none or to a role its owner does not hold (issue
/// 605), by nobody; of what is there and what was deleted, in pages
/// smaller than a scan. `stores` and `folders` ask `access_policy`, made by
/// `admitting_policy` with `memberships`.
pub async fn lists_admit_what_check_decides(
    stores: &EntityStores,
    folders: &dyn EntityStore<Folder>,
    memberships: &StoreMemberships,
    access_policy: &dyn AccessPolicy,
) {
    memberships.bind(&stores.groups);
    let system = SecurityContext::system();
    let (alice, bob) = (UserId::new(), UserId::new());
    let (hers, his) = (ActorId::User(alice), ActorId::User(bob));
    let agent = ActorId::Agent(AgentId::new());
    // A role and one of a limit, which the owner need not hold (issue 605).
    let (role, limit) = (RoleId::new(), RoleId::new());
    let group = |name: &str, member: ActorId| Group {
        members: vec![member],
        ..Group::team(scoped(name), hers)
    };
    let (mut team, mut gone) = (group("team", his), group("gone", his));
    // The participants of a channel, among them an agent.
    let channel_id = ChannelId::new();
    let participants = ScopedName::new(
        Group::PARTICIPANTS,
        Scope::ChannelScope { session_id: SessionId::new(), channel_id },
    )
    .unwrap();
    let mut place =
        Group { id: GroupId::of_channel(channel_id), name: participants, ..group("place", agent) };
    for group in [&mut team, &mut gone, &mut place] {
        stores.groups.create(&system, group).await.expect("create group");
    }
    assert!(stores
        .groups
        .delete(&system, gone.id, &Removal::now(system.caller_id))
        .await
        .expect("delete group"));

    let subjects = [
        Subject::Actor(his),
        Subject::Role(role),
        Subject::Role(limit),
        Subject::Group(team.id),
        Subject::Group(gone.id),
        Subject::Group(place.id),
        Subject::Everyone,
    ];
    let mut made = Vec::new();
    for owner in [hers, his, agent, ActorId::System] {
        made.push(SecurityAttributes::owned_by(owner));
        for subject in subjects {
            for grant in Grant::ALL {
                made.push(SecurityAttributes::owned_by(owner).granting(subject, grant));
            }
        }
        // Two entries that admit a limited caller together.
        for grant in Grant::ALL {
            let both = SecurityAttributes::owned_by(owner).granting(Subject::Role(role), grant);
            made.push(both.granting(Subject::Role(limit), grant));
        }
    }
    // Deleted by two deletions, every other one by each.
    let (one, other) = (Removal::now(system.caller_id), Removal::now(system.caller_id));
    for (index, security_attributes) in made.into_iter().enumerate() {
        let mut folder = Folder { security_attributes, ..Folder::of(alice) };
        folders.create(&system, &mut folder).await.expect("create folder");
        if index % 3 == 0 {
            let removal = if index % 2 == 0 { &one } else { &other };
            assert!(folders.delete(&system, folder.id, removal).await.expect("delete folder"));
        }
    }
    let there = all_folders(folders, &system, Presence::Present).await;
    let deleted = all_folders(folders, &system, Presence::Deleted).await;
    let with_one = all_folders(folders, &system, Presence::DeletedWith(one.id)).await;

    let contexts = [
        SecurityContext::new(hers, SessionId::new(), ChannelId::new()),
        SecurityContext::new(his, SessionId::new(), ChannelId::new()),
        SecurityContext::new(ActorId::User(UserId::new()), SessionId::new(), ChannelId::new()),
        SecurityContext::new(his, SessionId::new(), ChannelId::new()).with_roles(vec![role], None),
        SecurityContext::new(his, SessionId::new(), ChannelId::new()).next(agent, his, his),
        SecurityContext::new(his, SessionId::new(), ChannelId::new())
            .next(agent, his, his)
            .with_roles(vec![role], Some(Vec::new())),
        SecurityContext::new(his, SessionId::new(), ChannelId::new())
            .next(agent, his, his)
            .with_roles(vec![role], Some(vec![limit])),
        SecurityContext::default(),
    ];
    for context in &contexts {
        for (presence, verb, stored) in [
            (Presence::Present, Verb::Get, &there),
            (Presence::Deleted, Verb::ReadDeleted, &deleted),
            (Presence::DeletedWith(one.id), Verb::ReadDeleted, &with_one),
        ] {
            let readable = checked(access_policy, context, verb, stored).await;
            let listed: Vec<FolderId> = all_folders(folders, context, presence)
                .await
                .iter()
                .map(|folder| folder.id)
                .collect();
            assert_eq!(
                listed, readable,
                "listed what is read one by one, among {presence:?}, for {context:?}"
            );
        }
    }
}

/// The ids of the folders of `stored` that `access_policy` lets `context` do `verb` with, asked
/// one by one.
async fn checked(
    access_policy: &dyn AccessPolicy,
    context: &SecurityContext,
    verb: Verb,
    stored: &[Folder],
) -> Vec<FolderId> {
    let mut readable = Vec::new();
    for folder in stored {
        let action = ActionType::entity(Folder::KIND, verb, &folder.security_attributes);
        if access_policy.check(context, action).await {
            readable.push(folder.id);
        }
    }
    readable
}

/// Every folder of `presence` that `context` lists, in pages of a few.
async fn all_folders(
    folders: &dyn EntityStore<Folder>,
    context: &SecurityContext,
    presence: Presence,
) -> Vec<Folder> {
    let mut query = Query::all().limited(7);
    let mut all = Vec::new();
    loop {
        let page = match presence {
            Presence::Present => folders.list(context, &query).await,
            Presence::Deleted => {
                folders.list_deleted(context, &query).await.map(|Page { items, next }| Page {
                    items: items.into_iter().map(|deleted| deleted.entity).collect(),
                    next,
                })
            }
            Presence::DeletedWith(removal_id) => {
                folders.list_deleted_with(context, removal_id, &query).await
            }
        }
        .expect("list folders");
        all.extend(page.items);
        let Some(next) = page.next else { return all };
        query = query.after(next);
    }
}
