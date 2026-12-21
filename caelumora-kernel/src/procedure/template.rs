//! Creating a session from a template: the procedure over the sessions, the agents, the workspaces
//! and the projects.
//!
//! The domain says what each participant of a template is for a session
//! (`ParticipantTemplate::request`); the requests are resolved here against the store, on behalf of
//! whoever creates the session. What is found or made is found or made by its owner: an agent by
//! the `AgentManager`, a workspace by the `WorkspaceManager` (`find_or_create`). The agents are
//! found or made once the session is, and taken into it as anyone is taken into a running session.

use crate::agent::AgentSpec;
use crate::kernel::Kernel;
use crate::procedure::project::move_to;
use crate::procedure::workspace::require_attachable;
use crate::session::procedure::in_session::{ChannelAt, SessionAt};
use crate::session::procedure::participant::{take_in, Entry};
use crate::session::procedure::{establish, record_creation};
use crate::session::{SessionError, SessionLoop, SessionSpec};
use crate::workspace::{WorkspaceManager, WorkspaceSpec};
use anyhow::{Error, Result};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{HistoryAccess, Participant, ThreadId};
use caelumora_domain::group::GroupId;
use caelumora_domain::lock::Key;
use caelumora_domain::security::Subject;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::template::{
    ParticipantRequest, ScopeTemplate, SessionTemplate, SessionTemplateId, TemplateResult,
    WorkspaceTemplate,
};
use caelumora_domain::value::language::Language;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::time_zone::TimeZone;
use caelumora_domain::workspace::{WorkspaceChoice, WorkspaceId};
use caelumora_entity::compensation::CompensationLog;
use caelumora_locks::{Conflict, Locks, Procedure};
use caelumora_security::{ActionType, Enforcement, SecurityContext};
use caelumora_store::EntityStores;
use std::sync::Arc;

/// Creates a session from a template and starts it, holding it until it is complete: its
/// workspace, its participants and its project. If any of it fails, its creation is rolled back,
/// with what was made in its scope or for it.
pub struct Create {
    context: SecurityContext,
    /// Chosen before it is built, so that it is held before anyone can find it.
    id: SessionId,
    template_id: SessionTemplateId,
    spec: SessionSpec,
}

impl Create {
    /// Creates a session from the template `template_id` as `spec` asks, on behalf of `context`,
    /// whose user owns it and is the template's "user" (`make_from_template`).
    pub fn from_template(
        context: &SecurityContext,
        template_id: SessionTemplateId,
        spec: SessionSpec,
    ) -> Self {
        Self { context: context.clone(), id: SessionId::new(), template_id, spec }
    }
}

#[async_trait]
impl Procedure for Create {
    type Plan = ();
    type Output = Arc<SessionLoop>;
    type Error = SessionError;
    type Context = Kernel;

    async fn enumerate(&self, _: &Kernel, locks: &mut Locks<'_>) -> Result<(), Conflict> {
        locks.exclusive(Key::Session(self.id))?;
        // The project it is put into, which must not go meanwhile.
        if let Some(project) = self.spec.project {
            locks.shared(Key::Project(project))?;
        }
        Ok(())
    }

    /// # Errors
    /// As `make_from_template`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<Arc<SessionLoop>, SessionError> {
        let Self { context, id, template_id, spec } = self;
        record_creation(log, &kernel.session_register().kernel()?, id);
        make_from_template(log, kernel, &context, locks, id, template_id, spec).await
    }
}

/// Creates session `id` from the template `template_id` as `spec` asks, on behalf of `context`,
/// whose user owns it and is the template's "user", and starts it.
///
/// It is for a procedure that holds the session until it is complete, as `locks` prove to its
/// steps, and rolls its creation back if any of it fails. Creating the session is asked for before
/// anything of others is, and before anything is found or made for it, so that who may not create
/// it learns nothing of the agents, the workspace or anyone's clearance. In this order:
///
/// 1. what `spec` names is checked, its name, language and time zone, and the template read;
/// 2. `CreateSession` is asked;
/// 3. the workspace `spec` chooses of the user's own must be theirs to attach
///    (`require_attachable`), which is done as the session is made;
/// 4. the users and personalities the template names are found (`resolve_participants`);
/// 5. the session is built and established (`establish`). A channel whose components the owner
///    cannot read is left out as a session opens, but making it is the owner's own request, and
///    refused as creating a channel refuses it;
/// 6. the workspace to be found or made for it is, once the session is, so that one of its scope is
///    made where `context` may put it, and attached. One made is deleted and purged by `log` if a
///    later step fails, as one outside the session's scope would not go with the session;
/// 7. the rest (`complete`).
///
/// # Errors
/// - `StoreError::PermissionDenied` if `context` may make no session (`owner_of_new`), and whatever
///   else the store reports, also if the template, a user or a personality it names does not exist
///   or may not be read;
/// - a `ValueError` if the name `spec` asks for is no name, its language no language tag or its
///   time zone no time zone;
/// - a `TemplateError` if the template cannot be made into a session;
/// - `SessionError::ChannelUnavailable` if the components of one of its channels cannot be read in
///   the owner's name;
/// - what attaching an existing workspace, making one or sharing one reports;
/// - as `establish` and `complete`.
async fn make_from_template(
    log: &mut CompensationLog,
    kernel: &Kernel,
    context: &SecurityContext,
    locks: &Locks<'_>,
    id: SessionId,
    template_id: SessionTemplateId,
    spec: SessionSpec,
) -> Result<Arc<SessionLoop>, SessionError> {
    let stores = kernel.entity_stores();
    let owner = stores.sessions.owner_of_new(context)?;
    // Before anything is found or made for it.
    let name = Name::optional(spec.name.as_deref()).map_err(Error::from)?;
    let language = Language::optional(spec.language.as_deref()).map_err(Error::from)?;
    let time_zone = TimeZone::optional(spec.time_zone.as_deref()).map_err(Error::from)?;
    let template =
        stores.session_templates.get(context, template_id).await.map_err(|e| match e
            .not_found::<SessionTemplate>()
        {
            Some(id) => SessionError::TemplateNotFound(id),
            None => SessionError::Store(e),
        })?;
    let attributes = Session::attributes_of(id, owner, &template.access);
    let creating = ActionType::create(Session::KIND, &attributes);
    kernel.access_policy().require(context, creating, StoreError::PermissionDenied).await?;
    let workspaces = kernel.workspace_manager();
    let existing = match &spec.workspace {
        Some(WorkspaceChoice::Existing { id: chosen, .. }) => {
            require_attachable(kernel, context, *chosen, id).await?;
            Some(*chosen)
        }
        _ => None,
    };
    let (users, agents) = resolve_participants(stores, context, &template, id, owner).await?;
    let name = name.unwrap_or_else(|| template.name.name.clone());
    let built = template.build(id, owner, name, language, time_zone, users.clone());
    let (mut session, channels) = built.map_err(Error::from)?;
    session.workspace = existing;
    let session_loop = establish(kernel, context, session, channels).await?;
    for (channel, run) in session_loop.listed_channels() {
        session_loop.running(channel.id, run)?;
    }
    let wanted = wanted_workspace(&template, &spec, &session_loop);
    let resolved = match &wanted {
        Some(wanted) => Some(resolve_workspace(workspaces, context, wanted, id, owner).await?),
        None => None,
    };
    if let Some((made, true)) = resolved {
        let workspaces = Arc::clone(workspaces);
        log.record("making the session's workspace", async move {
            let system = SecurityContext::system();
            workspaces.delete(&system, made).await?;
            Ok(workspaces.purge(&system, made).await.map(drop)?)
        });
    }
    if let Some((workspace, _)) = resolved {
        let locked = locks.locked(Key::Session(id))?;
        let in_session = SessionAt::Running(Arc::clone(&session_loop));
        let attaching = in_session.set_workspace(&locked, context, Some(workspace)).await?;
        log.keep("attaching the session's workspace", attaching);
    }
    let participants = (users, agents);
    complete(log, kernel, context, locks, &template, &session_loop, &spec, participants).await?;
    Ok(session_loop)
}

/// The workspace to be found or made for `session`, made from `template` as `spec` asks: one
/// `spec` chooses to be made for it alone, in its scope, else the template's; none where `spec`
/// chooses none or one of the user's own.
fn wanted_workspace(
    template: &SessionTemplate,
    spec: &SessionSpec,
    session: &SessionLoop,
) -> Option<WorkspaceTemplate> {
    match &spec.workspace {
        None => template.workspace.clone(),
        Some(WorkspaceChoice::New { storage, classification }) => Some(WorkspaceTemplate {
            name: session.name(),
            scope: ScopeTemplate::SessionScope,
            storage: storage.clone(),
            classification: classification.clone(),
            description: None,
        }),
        Some(WorkspaceChoice::None | WorkspaceChoice::Existing { .. }) => None,
    }
}

/// Completes `session`, just made from `template` as `spec` asks on behalf of `context`, its
/// workspace attached. In this order:
///
/// 1. the template's agents are found or made and taken in, and its users and agents, the
///    `participants` as `resolve_participants` gives them, taken into the channels that name them
///    as their founders;
/// 2. the workspace `spec` chooses of the user's own is shared with the session's participants as
///    far as it says, now that there is a session to share it with;
/// 3. the session is put into the shared project `spec` names (`move_to`).
///
/// # Errors
/// What finding or making the agents reports, or taking them in, sharing the workspace or putting
/// the session into the project.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
async fn complete(
    log: &mut CompensationLog,
    kernel: &Kernel,
    context: &SecurityContext,
    locks: &Locks<'_>,
    template: &SessionTemplate,
    session: &Arc<SessionLoop>,
    spec: &SessionSpec,
    participants: TemplateParticipants,
) -> Result<(), SessionError> {
    take_in_participants(log, kernel, context, locks, template, session, participants).await?;
    if let Some(WorkspaceChoice::Existing { id, share: Some(grant) }) = &spec.workspace {
        let controller = kernel.workspace_manager().controller(context, *id).await?;
        let group = Subject::Group(GroupId::of_session(session.id()));
        controller.share(context, group, *grant).await.map_err(Error::from)?;
    }
    if let Some(project) = spec.project {
        move_to(log, kernel, session.controller(), context, locks, Some(project)).await?;
    }
    Ok(())
}

/// The participants of a session template as they are found for a session (`resolve_participants`):
/// its users, each with its name in the template, and the agents it names, to be found or made once
/// the session is.
type TemplateParticipants = (Vec<(String, Participant)>, Vec<(String, AgentSpec)>);

/// The users of `template` for the session `session_id` of `owner`, each with its name in the
/// template, found in `stores` as `context`; and the agents it names, with their names in the
/// template, which are found or made once the session is (`take_in_participants`), each asked for
/// with the id of its personality, found in `stores` by its name in exactly its scope.
///
/// # Errors
/// A `TemplateError` if the template cannot be made into a session; a `StoreError` if a user or a
/// personality it names does not exist, or the caller may not read the personality, or the store
/// refuses or fails.
async fn resolve_participants(
    stores: &EntityStores,
    context: &SecurityContext,
    template: &SessionTemplate,
    session_id: SessionId,
    owner: ActorId,
) -> Result<TemplateParticipants> {
    let requests = template
        .participants
        .iter()
        .map(|p| p.request(session_id, owner).map(|request| (p.name().to_string(), request)))
        .collect::<TemplateResult<Vec<_>>>()?;
    let (mut participants, mut agents) = (Vec::with_capacity(requests.len()), Vec::new());
    for (name, request) in requests {
        match request {
            ParticipantRequest::User(id) => {
                // Only to find out that the user exists: the participant is the reference.
                stores.users.get(context, id).await?;
                participants.push((name, Participant::User(id)));
            }
            ParticipantRequest::Agent { name: agent_name, personality } => {
                let personality = stores.personalities.find_by_name(context, &personality).await?;
                let spec =
                    AgentSpec::new(agent_name.name.as_str(), agent_name.scope, personality.id);
                agents.push((name, spec))
            }
        }
    }
    Ok((participants, agents))
}

/// Takes the participants `template` names, as `resolve_participants` gives them, into the channels
/// of `session`, made from it, that name them, as their founders (`participant::take_in`), on
/// behalf of `context`, who made it.
///
/// An agent is found or made by the `AgentManager` (`find_or_create`) once the session is, so that
/// one of its scope is made where `context` may put it, and taken into the session first, as
/// whoever may change it adds one (`UpdateSession`). What is taken in is taken back by `log` if a
/// later step fails.
///
/// # Errors
/// As `AgentManager::find_or_create`; `StoreError::PermissionDenied` if `context` may not change
/// the session; as `participant::take_in`; who took part before stays.
async fn take_in_participants(
    log: &mut CompensationLog,
    kernel: &Kernel,
    context: &SecurityContext,
    locks: &Locks<'_>,
    template: &SessionTemplate,
    session: &Arc<SessionLoop>,
    (users, agents): TemplateParticipants,
) -> Result<()> {
    let channels = session.session().channels.clone();
    // It runs: it was just made.
    let in_session = SessionAt::Running(Arc::clone(session));
    let mut founders: Vec<(String, ActorId)> =
        users.into_iter().map(|(name, user)| (name, user.actor_id())).collect();
    for (name, spec) in agents {
        let (agent, _) = kernel.agent_manager().find_or_create(context, &spec).await?;
        let participant = ActorId::Agent(agent.id);
        let document = session.session();
        let changing = ActionType::update(Session::KIND, &document.security_attributes);
        kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
        let added = Entry::Added;
        take_in(log, kernel, &in_session, context, locks, participant, added, None).await?;
        founders.push((name, participant));
    }
    for (name, participant) in founders {
        for channel in template.channels_of(&name, &channels) {
            let channel = session
                .channel(channel)
                .ok_or(SessionError::ChannelNotFound { session: session.id(), channel })?;
            let line = ThreadId::line(channel.id());
            let channel = ChannelAt::Running(channel);
            let into = Some((&channel, HistoryAccess::None, line));
            let founding = Entry::Founding;
            take_in(log, kernel, &in_session, context, locks, participant, founding, into).await?;
        }
    }
    Ok(())
}

/// The workspace `template` names for the session `session_id` of `owner`, found or made as
/// `context` (`WorkspaceManager::find_or_create`), with whether it was made.
///
/// # Errors
/// `TemplateError::UnsupportedScope` for a group scope, `OwnerNotAUser` for a user's scope of an
/// owner who is no user; what `WorkspaceManager::find_or_create` reports, `InAnotherStorage` if the
/// one of its name is in another storage.
async fn resolve_workspace(
    workspaces: &WorkspaceManager,
    context: &SecurityContext,
    template: &WorkspaceTemplate,
    session_id: SessionId,
    owner: ActorId,
) -> Result<(WorkspaceId, bool)> {
    let spec = WorkspaceSpec {
        description: template.description.as_ref().map(|d| d.as_str().to_string()),
        classification: template.classification.clone(),
        ..WorkspaceSpec::new(
            template.name.as_str(),
            template.scope.instantiate(session_id, owner)?,
            &template.storage,
        )
    };
    let (workspace, made) = workspaces.find_or_create(context, &spec).await?;
    Ok((workspace.id, made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentError;
    use crate::agent::AgentManager;
    use crate::component::BUNDLE_REF_KIND;
    use crate::session::testing::*;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, Personality, PersonalityId};
    use caelumora_domain::approval::ApprovalStrategy;
    use caelumora_domain::channel::{moderation_components, InternalActor};
    use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::config::{AppConfig, BackendConfig, WorkspacesConfig};
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::project::ProjectId;
    use caelumora_domain::query::Query;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::Grant;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::Session;
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::template::testing::make_channel_template;
    use caelumora_domain::template::testing::make_template;
    use caelumora_domain::template::{ChannelTemplate, InternalActorTemplate};
    use caelumora_domain::template::{ParticipantTemplate, ScopeTemplate, TemplateError};
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserProfile;
    use caelumora_domain::user::{User, UserId};
    use caelumora_domain::value::name::{Name, ScopedName};
    use caelumora_domain::value::ValueError;
    use caelumora_domain::workspace::Workspace;
    use caelumora_events::bus::EventBus;
    use caelumora_security::{AccessPolicy, ActionType, Policies, Verb};
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::testing::record_users;
    use caelumora_store::Persistence;
    use serde_json::json;
    use std::fs;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, OnceLock};

    /// Allows everything but listing agents.
    #[derive(Debug)]
    struct NoAgentLookup;

    #[async_trait::async_trait]
    impl AccessPolicy for NoAgentLookup {
        async fn check(&self, _context: &SecurityContext, action: ActionType<'_>) -> bool {
            !matches!(action, ActionType::List(kind) if kind == Agent::KIND)
        }
    }

    fn template(participants: Vec<ParticipantTemplate>) -> SessionTemplate {
        SessionTemplate { participants, ..make_template("pairing") }
    }

    fn helper(personality: &Personality) -> ParticipantTemplate {
        ParticipantTemplate::Agent {
            name: Name::new("helper").unwrap(),
            scope: ScopeTemplate::GlobalScope,
            personality: personality.name.clone(),
        }
    }

    async fn store_with_personality(store: Persistence) -> (Persistence, Personality) {
        let mut personality = make_personality("plain");
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .personalities
            .create(&SecurityContext::system(), &mut personality)
            .await
            .unwrap();
        (store, personality)
    }

    /// The participants of `template` as `make_from_template` finds them
    /// in `store`, checked by `policies`, or makes them there: its users and approvers, then - once
    /// the session is stored, owned by `owner` - its agents (`AgentManager::find_or_create`).
    async fn resolve(
        store: &Persistence,
        policies: &Policies,
        context: &SecurityContext,
        template: &SessionTemplate,
        session_id: SessionId,
        owner: UserId,
    ) -> Result<Vec<(String, Participant)>> {
        let events = Arc::new(EventBus::new(policies));
        let stores = EntityStores::open(store, policies).unwrap();
        let agents = AgentManager::in_stores(&stores, &events, policies);
        let (mut participants, named) =
            resolve_participants(&stores, context, template, session_id, ActorId::User(owner))
                .await?;
        let system = SecurityContext::system();
        let sessions = &stores.sessions;
        // Of what `make_from_template` stores before it makes the agents - the session with its
        // groups, its own project and its channels (`session::procedure::persist`) - only the
        // document: making the agents reads no more of it (issue 486).
        if sessions.get(&system, session_id).await.is_err() {
            let mut session = Session {
                security_attributes: SecurityAttributes::owned_by(ActorId::User(owner)),
                ..bare_session(session_id)
            };
            sessions.create(&system, &mut session).await.unwrap();
        }
        for (name, spec) in named {
            let (made, _) = agents.find_or_create(context, &spec).await?;
            participants.push((name, Participant::Agent(made.id)));
        }
        Ok(participants)
    }

    fn as_user(owner: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(owner))
    }

    #[tokio::test]
    async fn an_agent_is_created_only_when_the_lookup_finds_none() {
        let policies = Policies::permitting_all();
        let owner = UserId::new();
        let (store, personality) = store_with_personality(Persistence::in_memory()).await;
        let template = template(vec![helper(&personality)]);

        // None there yet: one is made, owned by the creator, and found the next time.
        let first = resolve(&store, &policies, &as_user(owner), &template, SessionId::new(), owner)
            .await
            .expect("created");
        let again = resolve(&store, &policies, &as_user(owner), &template, SessionId::new(), owner)
            .await
            .expect("found");
        let (Participant::Agent(first), Participant::Agent(again)) = (&first[0].1, &again[0].1)
        else {
            panic!("agents")
        };
        assert_eq!(first, again, "the same agent, not a second one");
        let agent = EntityStores::open(&store, &policies)
            .unwrap()
            .agents
            .get(&SecurityContext::system(), *first)
            .await
            .unwrap();
        assert_eq!(agent.personality_id, personality.id);
        assert_eq!(agent.security_attributes.owner_id, ActorId::User(owner));

        // A lookup that fails is an error, not a reason to make another.
        let policies = Policies::by_default_rules(Arc::new(NoAgentLookup));
        let (store, personality) = store_with_personality(Persistence::in_memory()).await;
        let refused = resolve(
            &store,
            &policies,
            &as_user(owner),
            &self::template(vec![helper(&personality)]),
            SessionId::new(),
            owner,
        )
        .await
        .expect_err("the lookup is refused");
        assert!(
            matches!(
                refused.downcast_ref::<AgentError>(),
                Some(AgentError::Store(StoreError::PermissionDenied(_)))
            ),
            "{refused}"
        );
    }

    #[tokio::test]
    async fn a_personality_is_found_by_its_name_in_exactly_the_scope_named() {
        let policies = Policies::permitting_all();
        let owner = UserId::new();
        let system = SecurityContext::system();
        let (store, global) = store_with_personality(Persistence::in_memory()).await;
        let stores = EntityStores::open(&store, &policies).unwrap();
        let mut own = Personality {
            id: PersonalityId::new(),
            name: ScopedName::new("plain", Scope::UserScope { user_id: owner }).unwrap(),
            ..global.clone()
        };
        stores.personalities.create(&system, &mut own).await.unwrap();
        let naming = |personality: ScopedName| {
            template(vec![ParticipantTemplate::Agent {
                name: Name::new("helper").unwrap(),
                scope: ScopeTemplate::SessionScope,
                personality,
            }])
        };
        let context = as_user(owner);

        for expected in [&global, &own] {
            let session = SessionId::new();
            let template = naming(expected.name.clone());
            let made = resolve(&store, &policies, &context, &template, session, owner)
                .await
                .expect("the one of that name in the scope named");
            let Participant::Agent(made) = made[0].1 else { panic!("an agent") };
            let made = stores.agents.get(&system, made).await.unwrap();
            assert_eq!(made.personality_id, expected.id, "what is kept of the name is the id");
        }

        let elsewhere =
            ScopedName::new("plain", Scope::UserScope { user_id: UserId::new() }).unwrap();
        let refused =
            resolve(&store, &policies, &context, &naming(elsewhere), SessionId::new(), owner)
                .await
                .expect_err("none of that name lies in that scope");
        assert!(
            matches!(
                refused.downcast_ref::<StoreError>(),
                Some(StoreError::NotFound { entity: "personality", .. })
            ),
            "{refused}"
        );
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn an_agent_is_reused_only_in_the_scope_asked_for_and_of_its_personality() {
        let policies = Policies::permitting_all();
        let owner = UserId::new();
        let (store, plain) = store_with_personality(Persistence::in_memory()).await;
        let stores = EntityStores::open(&store, &policies).unwrap();
        let system = SecurityContext::system();
        let mut other = Personality {
            id: PersonalityId::new(),
            name: ScopedName::new("other", Default::default()).unwrap(),
            ..plain.clone()
        };
        stores.personalities.create(&system, &mut other).await.unwrap();
        let mut own = Agent::new(
            ScopedName::new("helper", Scope::UserScope { user_id: owner }).unwrap(),
            plain.id,
            ActorId::User(owner),
        );
        stores.agents.create(&system, &mut own).await.unwrap();
        let in_scope = |scope| {
            template(vec![ParticipantTemplate::Agent {
                name: Name::new("Helper").unwrap(),
                scope,
                personality: plain.name.clone(),
            }])
        };
        let made = |participants: Vec<(String, Participant)>| match participants[0].1 {
            Participant::Agent(id) => id,
            _ => panic!("an agent"),
        };

        let reused = resolve(
            &store,
            &policies,
            &as_user(owner),
            &in_scope(ScopeTemplate::UserScope),
            SessionId::new(),
            owner,
        )
        .await
        .unwrap();
        assert_eq!(made(reused), own.id, "the user's own, with its memory");

        let session_id = SessionId::new();
        let shadowing = made(
            resolve(
                &store,
                &policies,
                &as_user(owner),
                &in_scope(ScopeTemplate::SessionScope),
                session_id,
                owner,
            )
            .await
            .unwrap(),
        );
        assert_ne!(shadowing, own.id, "the user's lies in another scope: a new one shadows it");
        assert_eq!(
            stores.agents.get(&system, shadowing).await.unwrap().name.scope,
            Scope::SessionScope { session_id }
        );

        let global = made(
            resolve(
                &store,
                &policies,
                &as_user(owner),
                &in_scope(ScopeTemplate::GlobalScope),
                SessionId::new(),
                owner,
            )
            .await
            .unwrap(),
        );
        let again = made(
            resolve(
                &store,
                &policies,
                &as_user(owner),
                &in_scope(ScopeTemplate::GlobalScope),
                SessionId::new(),
                owner,
            )
            .await
            .unwrap(),
        );
        assert_eq!(global, again, "one global agent, although the user's own lies further in");
        assert_ne!(global, own.id);

        let taken = ParticipantTemplate::Agent {
            name: Name::new("helper").unwrap(),
            scope: ScopeTemplate::GlobalScope,
            personality: other.name.clone(),
        };
        let refused = resolve(
            &store,
            &policies,
            &as_user(owner),
            &template(vec![taken]),
            SessionId::new(),
            owner,
        )
        .await
        .expect_err("the global one is of another personality");
        assert!(
            matches!(
                refused.downcast_ref::<AgentError>(),
                Some(AgentError::OfAnotherPersonality(name)) if *name == "helper"
            ),
            "{refused}"
        );
        assert_eq!(
            stores.agents.list(&system, &Query::all()).await.map(|page| page.items).unwrap().len(),
            3,
            "and none is made: the user's, the session's, the global one"
        );
    }

    /// Allows everything, and has another make the agent `helper` between a
    /// template's lookup and its making it, as the first to ask to make one
    /// (issue 250).
    #[derive(Debug, Default)]
    struct MadeMeanwhile {
        /// What the stores keep, written to past the policy, which is this.
        store: OnceLock<Arc<MemoryStore>>,
        personality: OnceLock<Personality>,
        made: AtomicBool,
    }

    #[async_trait::async_trait]
    impl AccessPolicy for MadeMeanwhile {
        async fn check(&self, _context: &SecurityContext, action: ActionType<'_>) -> bool {
            use std::sync::atomic::Ordering;
            let creating = |kind, verb| kind == Agent::KIND && verb == Verb::Create;
            if matches!(action, ActionType::Entity { kind, verb, .. } if creating(kind, verb))
                && !self.made.swap(true, Ordering::SeqCst)
            {
                let (Some(store), Some(personality)) = (self.store.get(), self.personality.get())
                else {
                    return true;
                };
                let mut other = Agent::new(
                    ScopedName::new("helper", Scope::GlobalScope).unwrap(),
                    personality.id,
                    ActorId::User(UserId::new()),
                );
                let store = Persistence::over(Arc::<MemoryStore>::clone(store)).unwrap();
                EntityStores::open(&store, &Policies::permitting_all())
                    .unwrap()
                    .agents
                    .create(&SecurityContext::system(), &mut other)
                    .await
                    .unwrap();
            }
            true
        }
    }

    #[tokio::test]
    async fn an_agent_made_meanwhile_is_looked_up_again() {
        let owner = UserId::new();
        let manager = Arc::new(MadeMeanwhile::default());
        let memory = Arc::new(MemoryStore::new());
        manager.store.set(Arc::clone(&memory)).unwrap();
        let policies = Policies::by_default_rules(Arc::<MadeMeanwhile>::clone(&manager));
        let (store, personality) = store_with_personality(Persistence::over(memory).unwrap()).await;
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        manager.personality.set(personality.clone()).unwrap();

        let participants = resolve(
            &store,
            &policies,
            &as_user(owner),
            &template(vec![helper(&personality)]),
            SessionId::new(),
            owner,
        )
        .await
        .expect("the one made meanwhile");
        let agents =
            stores.agents.list(&system, &Query::all()).await.map(|page| page.items).unwrap();
        assert_eq!(agents.len(), 1, "no second one");
        assert!(
            matches!(
                participants[0].1,
                Participant::Agent(id)
                    if id == agents[0].id
                        && agents[0].security_attributes.owner_id != ActorId::User(owner)
            ),
            "the other's"
        );
    }

    #[tokio::test]
    async fn an_agent_the_caller_may_not_read_keeps_its_name() {
        use caelumora_security::OwnershipPolicy;
        let (owner, other) = (UserId::new(), UserId::new());
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let (store, personality) = store_with_personality(Persistence::in_memory()).await;
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        stores
            .agents
            .create(
                &system,
                &mut Agent::new(
                    ScopedName::new("helper", Scope::GlobalScope).unwrap(),
                    personality.id,
                    ActorId::User(other),
                ),
            )
            .await
            .unwrap();

        let refused = resolve(
            &store,
            &policies,
            &as_user(owner),
            &template(vec![helper(&personality)]),
            SessionId::new(),
            owner,
        )
        .await
        .expect_err("the name is another's");
        assert!(
            matches!(
                refused.downcast_ref::<AgentError>(),
                Some(AgentError::Store(StoreError::NameTaken { entity: "agent" }))
            ),
            "{refused}"
        );
        assert_eq!(
            stores.agents.list(&system, &Query::all()).await.map(|page| page.items).unwrap().len(),
            1,
            "and no second one is made"
        );
    }

    #[tokio::test]
    async fn a_personality_of_a_session_makes_agents_only_within_it() {
        let policies = Policies::permitting_all();
        let owner = UserId::new();
        let (store, plain) = store_with_personality(Persistence::in_memory()).await;
        let stores = EntityStores::open(&store, &policies).unwrap();
        let system = SecurityContext::system();
        let session_id = SessionId::new();
        let mut sessions = Personality {
            id: PersonalityId::new(),
            name: ScopedName::new("planner", Scope::SessionScope { session_id }).unwrap(),
            ..plain
        };
        stores.personalities.create(&system, &mut sessions).await.unwrap();
        let in_scope = |scope| {
            template(vec![ParticipantTemplate::Agent {
                name: Name::new("planner").unwrap(),
                scope,
                personality: sessions.name.clone(),
            }])
        };

        resolve(
            &store,
            &policies,
            &as_user(owner),
            &in_scope(ScopeTemplate::SessionScope),
            session_id,
            owner,
        )
        .await
        .expect("an agent of its session");
        for (scope, session) in [
            (ScopeTemplate::SessionScope, SessionId::new()),
            (ScopeTemplate::UserScope, session_id),
            (ScopeTemplate::GlobalScope, session_id),
        ] {
            let refused = resolve(
                &store,
                &policies,
                &as_user(owner),
                &in_scope(scope.clone()),
                session,
                owner,
            )
            .await
            .expect_err("not one outside it");
            assert!(
                matches!(
                    refused.downcast_ref::<AgentError>(),
                    Some(AgentError::PersonalityOutOfScope(name)) if *name == "planner"
                ),
                "{scope:?}: {refused}"
            );
        }
        assert_eq!(
            stores.agents.list(&system, &Query::all()).await.map(|page| page.items).unwrap().len(),
            1,
            "none is made outside it"
        );
    }

    #[tokio::test]
    async fn the_owner_must_exist() {
        let policies = Policies::permitting_all();
        let owner = UserId::new();
        let store = Persistence::in_memory();
        let template = template(vec![ParticipantTemplate::User { name: "user".to_string() }]);

        let missing =
            resolve(&store, &policies, &as_user(owner), &template, SessionId::new(), owner)
                .await
                .expect_err("no such user");
        assert!(
            matches!(
                missing.downcast_ref::<StoreError>(),
                Some(StoreError::NotFound { entity: "user", .. })
            ),
            "{missing}"
        );

        EntityStores::open(&store, &policies)
            .unwrap()
            .users
            .create(&SecurityContext::system(), &mut User { id: owner, ..make_user("alice") })
            .await
            .unwrap();
        let participants =
            resolve(&store, &policies, &as_user(owner), &template, SessionId::new(), owner)
                .await
                .unwrap();
        assert!(matches!(
            participants[0],
            (ref name, Participant::User(id)) if name == "user" && id == owner
        ));

        let unbound = self::template(vec![ParticipantTemplate::User { name: "guest".to_string() }]);
        let error = resolve(&store, &policies, &as_user(owner), &unbound, SessionId::new(), owner)
            .await
            .expect_err("nobody fills it");
        assert!(
            matches!(error.downcast_ref::<TemplateError>(), Some(TemplateError::UnboundUser(_))),
            "{error}"
        );
    }

    /// The template "pairing", stored: one channel "main" for its "user", moderated by a broadcast
    /// and with an approver deciding by all. Returned with the user it is made for, stored too.
    async fn pairing(kernel: &Kernel) -> (UserId, SessionTemplate) {
        let system = SecurityContext::system();
        let owner = UserId::new();
        record_users(kernel.entity_stores(), &[&User { id: owner, ..make_user("alice") }]).await;
        let mut template = SessionTemplate {
            channels: vec![ChannelTemplate {
                components: moderation_components(None, Some("broadcast_policy")),
                internal_actors: vec![InternalActorTemplate::Approver {
                    strategy: ApprovalStrategy::All,
                }],
                ..make_channel_template("main")
            }],
            ..make_template("pairing")
        };
        kernel.entity_stores().session_templates.create(&system, &mut template).await.unwrap();
        (owner, template)
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt")]
    async fn a_session_is_created_from_a_template_for_its_owner() {
        let kernel = test_kernel();
        let (owner, template) = pairing(&kernel).await;
        let hers = SecurityContext::new(ActorId::User(owner));
        let mut profile = UserProfile::new(owner, None);
        profile.preferred_language = Some(Language::new("de").unwrap());
        kernel.entity_stores().user_profiles.create(&hers, &mut profile).await.unwrap();

        let session = kernel
            .create_session_from_template(&hers, template.id, SessionSpec::default())
            .await
            .expect("created and started");
        assert_eq!(session.name(), "pairing", "named after the template unless named");
        assert_eq!(session.session().security_attributes.owner_id, ActorId::User(owner));
        let main = session.channel_named("main").expect("the template's channel runs");
        assert!(main.user_actor(owner).is_some(), "the owner is the template's \"user\"");
        assert_eq!(
            (session.session().language.clone(), main.channel().language.clone()),
            (None, None),
            "not in the one the owner prefers: that is the frontend's to set"
        );
        let stored = kernel.entity_stores().channels.get(&hers, main.id()).await.unwrap();
        assert!(
            matches!(
                stored.internal_actors.as_slice(),
                [InternalActor::Approver(a)] if a.strategy == ApprovalStrategy::All
            ),
            "an approver deciding as the template says"
        );
        assert!(
            stored.internal_actors.iter().all(|internal| main.actor(internal.actor_id()).is_some()),
            "and its actor runs"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();

        let missing = kernel
            .create_session_from_template(&hers, SessionTemplateId::new(), SessionSpec::default())
            .await
            .expect_err("no such template");
        assert!(
            matches!(
                missing.downcast_ref::<SessionError>(),
                Some(SessionError::TemplateNotFound(_))
            ),
            "{missing}"
        );
        let not_a_user = kernel
            .create_session_from_template(
                &SecurityContext::system(),
                template.id,
                SessionSpec::default(),
            )
            .await
            .expect_err("the system owns no session");
        assert!(
            matches!(
                not_a_user.downcast_ref::<StoreError>(),
                Some(StoreError::PermissionDenied(_))
            ),
            "{not_a_user}"
        );

        let asked = kernel
            .create_session_from_template(
                &hers,
                template.id,
                SessionSpec {
                    name: Some("in French".to_string()),
                    language: Some("fr".to_string()),
                    ..SessionSpec::default()
                },
            )
            .await
            .expect("held in the language asked for");
        assert_eq!(
            asked.session().language,
            Some(Language::new("fr").unwrap()),
            "the session, issue 425"
        );
        let stored = kernel.entity_stores().sessions.get(&hers, asked.id()).await.unwrap();
        assert_eq!(
            stored.language,
            Some(Language::new("fr").unwrap()),
            "stored, not only in memory"
        );
        let no_tag = kernel
            .create_session_from_template(
                &hers,
                template.id,
                SessionSpec {
                    name: Some("in no language".to_string()),
                    language: Some("no language".to_string()),
                    ..SessionSpec::default()
                },
            )
            .await
            .expect_err("no language tag");
        assert!(no_tag.downcast_ref::<ValueError>().is_some(), "{no_tag}");
        let zoned = kernel
            .create_session_from_template(
                &hers,
                template.id,
                SessionSpec {
                    name: Some("in Berlin".to_string()),
                    time_zone: Some("Europe/Berlin".to_string()),
                    ..SessionSpec::default()
                },
            )
            .await
            .expect("held in the time zone asked for");
        assert_eq!(
            zoned.session().time_zone,
            Some(TimeZone::new("Europe/Berlin").unwrap()),
            "issue 424"
        );
        let no_zone = kernel
            .create_session_from_template(
                &hers,
                template.id,
                SessionSpec {
                    name: Some("nowhere".to_string()),
                    time_zone: Some("Europe/Atlantis".to_string()),
                    ..SessionSpec::default()
                },
            )
            .await
            .expect_err("no time zone");
        assert!(no_zone.downcast_ref::<ValueError>().is_some(), "{no_zone}");

        // A channel whose bundle she cannot read is refused, not left out: making it is her own
        // request. Nothing of it stays.
        let gone = ComponentDescriptor {
            params: serde_json::json!({ "name": "gone" }),
            ..ComponentDescriptor::new("policy", BUNDLE_REF_KIND)
        };
        let channel = ChannelTemplate {
            components: ComponentConfig { component_nodes: vec![gone] },
            ..template.channels[0].clone()
        };
        let mut broken = SessionTemplate {
            id: SessionTemplateId::new(),
            name: ScopedName::new("broken", Default::default()).unwrap(),
            channels: vec![channel],
            ..template
        };
        kernel
            .entity_stores()
            .session_templates
            .create(&SecurityContext::system(), &mut broken)
            .await
            .unwrap();
        let refused = kernel
            .create_session_from_template(&hers, broken.id, SessionSpec::default())
            .await
            .expect_err("a bundle she cannot read");
        let Some(&SessionError::ChannelUnavailable { session, .. }) =
            refused.downcast_ref::<SessionError>()
        else {
            panic!("unavailable: {refused}")
        };
        let system = SecurityContext::system();
        assert!(
            kernel.entity_stores().sessions.get(&system, session).await.is_err()
                && kernel.entity_stores().sessions.get_deleted(&system, session).await.is_err(),
            "rolled back"
        );
    }

    /// A session given one of its owner's workspaces is not made if the workspace
    /// cannot be shared with its participants as asked, as one that cannot be completed is not.
    #[tokio::test]
    async fn a_session_whose_workspace_cannot_be_shared_is_not_made() {
        let (kernel, passing) = failing_kernel(Workspace::KIND);
        let stores = kernel.entity_stores().clone();
        let (owner, template) = pairing(&kernel).await;
        let hers = SecurityContext::new(ActorId::User(owner));
        let system = SecurityContext::system();
        let mut docs = Workspace::new(
            ScopedName::new("docs", Scope::UserScope { user_id: owner }).unwrap(),
            "dev",
            Classification::default(),
            ActorId::User(owner),
        );
        stores.workspaces.create(&system, &mut docs).await.unwrap();

        passing.store(0, Ordering::SeqCst);
        kernel
            .create_session_from_template(
                &hers,
                template.id,
                SessionSpec {
                    workspace: Some(WorkspaceChoice::Existing {
                        id: docs.id,
                        share: Some(Grant::Read),
                    }),
                    ..SessionSpec::default()
                },
            )
            .await
            .expect_err("the workspace cannot be stored as shared");
        let made = stores.sessions.list(&system, &Query::all()).await.unwrap().items;
        let deleted = stores.sessions.list_deleted(&system, &Query::all()).await.unwrap().items;
        assert!(made.is_empty() && deleted.is_empty(), "rolled back: {made:?}, {deleted:?}");
    }

    /// A workspace made for a session from its template, outside its scope, which would not go with
    /// the session as its creation is rolled back, is taken back with its place by the procedure's
    /// compensation if completing the session fails.
    #[tokio::test]
    async fn a_workspace_made_for_a_session_not_made_is_taken_back() {
        let files = tempfile::tempdir().unwrap();
        let dev = BackendConfig::new("local", json!({ "root": files.path() }));
        let workspaces = WorkspacesConfig { storage: [("dev".to_string(), dev)].into() };
        let config = AppConfig { workspaces, ..Default::default() };
        let (kernel, passing) = failing_kernel_configured(Session::KIND, config);
        let stores = kernel.entity_stores().clone();
        let (owner, template) = pairing(&kernel).await;
        let mut template = SessionTemplate {
            id: SessionTemplateId::new(),
            name: ScopedName::new("with docs", Default::default()).unwrap(),
            workspace: Some(WorkspaceTemplate {
                name: Name::new("docs").unwrap(),
                scope: ScopeTemplate::UserScope,
                storage: "dev".to_string(),
                classification: Classification::default(),
                description: None,
            }),
            ..template
        };
        let system = SecurityContext::system();
        stores.session_templates.create(&system, &mut template).await.unwrap();
        let hers = SecurityContext::new(ActorId::User(owner));

        // The session is stored, then fails to be changed as the workspace is attached to it.
        passing.store(0, Ordering::SeqCst);
        kernel
            .create_session_from_template(&hers, template.id, SessionSpec::default())
            .await
            .expect_err("the session cannot be changed");
        let made = stores.workspaces.list(&system, &Query::all()).await.unwrap().items;
        let deleted = stores.workspaces.list_deleted(&system, &Query::all()).await.unwrap().items;
        assert!(made.is_empty() && deleted.is_empty(), "taken back: {made:?}, {deleted:?}");
        let places: Vec<_> = fs::read_dir(files.path()).unwrap().collect();
        assert!(places.is_empty(), "with its place: {places:?}");
    }

    /// A session whose creation fails after its workspace was attached has the workspace set back
    /// in the kernel's name before it goes, the attaching taken back as a step of its own.
    #[tokio::test]
    async fn a_workspace_attached_to_a_session_not_made_is_set_back_before_it_goes() {
        let files = tempfile::tempdir().unwrap();
        let dev = BackendConfig::new("local", json!({ "root": files.path() }));
        let workspaces = WorkspacesConfig { storage: [("dev".to_string(), dev)].into() };
        let config = AppConfig { workspaces, ..Default::default() };
        let (kernel, _) = failing_kernel_configured(Session::KIND, config);
        let stores = kernel.entity_stores().clone();
        let (owner, template) = pairing(&kernel).await;
        let mut template = SessionTemplate {
            id: SessionTemplateId::new(),
            name: ScopedName::new("with docs", Default::default()).unwrap(),
            workspace: Some(WorkspaceTemplate {
                name: Name::new("docs").unwrap(),
                scope: ScopeTemplate::UserScope,
                storage: "dev".to_string(),
                classification: Classification::default(),
                description: None,
            }),
            ..template
        };
        let system = SecurityContext::system();
        stores.session_templates.create(&system, &mut template).await.unwrap();
        let hers = SecurityContext::new(ActorId::User(owner));
        let mut events = kernel.event_bus().subscribe_all();

        // Put into a project that is not there, after its workspace was attached.
        let spec = SessionSpec { project: Some(ProjectId::new()), ..SessionSpec::default() };
        kernel
            .create_session_from_template(&hers, template.id, spec)
            .await
            .expect_err("no such project");
        let changes: Vec<_> = events
            .drain()
            .await
            .iter()
            .filter_map(|e| e.about::<Session>().map(|(_, change)| change.clone()))
            .collect();
        let set_back = changes
            .iter()
            .position(|change| {
                *change == EntityChange::Updated(json!({ "WorkspaceChanged": null }))
            })
            .expect("the workspace set back");
        let gone = changes.iter().position(|change| *change == EntityChange::Deleted);
        assert!(gone.is_some_and(|gone| set_back < gone), "set back before it goes: {changes:?}");
        let made = stores.workspaces.list(&system, &Query::all()).await.unwrap().items;
        assert!(made.is_empty(), "the workspace made for it taken back: {made:?}");
    }

    /// A session whose creation fails, one of a template that is not there, leaves nothing behind
    /// of what held it against the other processes.
    #[tokio::test]
    async fn a_session_not_created_leaves_nothing_of_its_hold_behind() {
        let (kernel, locks) = shared_kernel();
        let ctx = SecurityContext::default();
        let template = SessionTemplateId::new();
        let creating = Create::from_template(&ctx, template, SessionSpec::default());
        kernel.procedures().run(creating).await.expect_err("no such template");
        let forgotten = locks.forgotten.lock().unwrap();
        assert_eq!(forgotten.len(), 1, "what held it removed: {forgotten:?}");
    }
}
