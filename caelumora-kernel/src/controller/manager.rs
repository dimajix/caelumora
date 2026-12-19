//! `ControllerManager`: where the kernel gets its controllers - one per document or state held in
//! this instance, one per hand-out of a team's (issues 121, 406, 467, 658, 677) -, and what is read
//! of them or past them: whether an agent
//! exists, which its controller cannot tell, a channel's state where none is kept, and what an
//! actor is called - with it, how a channel speaks in someone's name.

use super::document::{NamedGroups, NamedUsers, StoredDocument};
use super::follower::{self, Follows};
use super::registry::LiveRegistry;
use super::{
    AgentController, ChannelController, ChannelStateController, LivePersonality, ProjectController,
    SessionController, TeamController, UserChannelStateController, UserController,
    WorkspaceController,
};
use crate::actor::ChannelAnswering;
use crate::backend::NamedBackends;
use crate::event::EventBus;
use crate::group::{GroupError, GroupManager, GroupResult, ParticipantGroups};
use crate::user::UserManager;
use crate::workspace::storage::WorkspaceStorage;
use caelumora_api::actor::Answering;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{AgentId, PersonalityId};
use caelumora_domain::channel::{Channel, ChannelId, ChannelState, ThreadId};
use caelumora_domain::event::EventPublisher;
use caelumora_domain::group::GroupId;
use caelumora_domain::project::ProjectId;
use caelumora_domain::security::Secured;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::state::State;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::user::{UserChannelState, UserId};
use caelumora_domain::workspace::WorkspaceId;
use caelumora_security::{Policies, SecurityContext};
use caelumora_store::history::HistoryStore;
use caelumora_store::{EntityStores, Persistence, StateStore};
use std::convert::Infallible;
use std::sync::{Arc, OnceLock};
use tracing::warn;

/// Where the kernel gets its controllers, in three ways that differ on purpose - and, beside them,
/// whether an agent exists (`agent_exists`), which the shared controllers cannot tell:
///
/// - `session_controller(document)` and `channel_controller(document)` give the controller of a
///   session's or a channel's document - the one that lives, held by a loop of an earlier run, or
///   one made - with the document taken over as the caller read it, with its own permissions: as
///   the session or the channel starts, or is changed while it does not run here (issue 658). They
///   follow no change made elsewhere: where the session runs, they are its one writer (issue 590).
/// - `…_controller(ctx, id)` gives the controller of an agent, a user, a workspace or a project
///   that this instance shares among all that use it (issues 121, 344, 467): the one that lives,
///   or loaded from the store if none does - to `ctx` only if it may read its document, as the
///   store asks (issue 659); the kernel asks in its own name. A personality is held live as well
///   (`live_personality`, issue 406). Hence an id rather than a document - whether to load is the
///   manager's to decide - and `async` and fallible. So are the controllers of a user's state in
///   a channel and of a channel's state (issue 658) - the latter by the controller of the
///   channel's document, which it announces through.
/// - `team_controller(ctx, id)` gives the controller of a team, which nothing holds live (issue
///   677): made anew at every hand-out, writing the team as stored, to `ctx` only if it reaches
///   it, read in their name.
///
/// A channel's state is also read without keeping a controller (`read_channel_state`): of the one
/// that lives, else as stored - what a view or an agent's runtime reads, whether the channel runs
/// or not.
#[derive(Debug)]
pub struct ControllerManager {
    stores: EntityStores,
    /// The companion by which the groups of the participants of sessions, channels and projects
    /// follow them (`GroupManager::participant_groups`), which their documents are built following.
    participants: Arc<ParticipantGroups>,
    /// The groups the access lists of the documents name, as their owner tells of them, and the
    /// users the members of a team or a project are: what their writing asks (`NamedGroups`,
    /// `NamedUsers`).
    named_groups: Arc<dyn NamedGroups>,
    named_users: Arc<dyn NamedUsers>,
    event_bus: Arc<EventBus>,
    /// Who may do what, and what may flow where: a workspace's controller
    /// asks who may change its files, and of a new classification (issue
    /// 304).
    policies: Policies,
    /// The storages of workspaces, by name, shared with the `WorkspaceManager` and the
    /// `ProcessReaper`: a workspace's controller holds its own.
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    /// The states and the histories: what the writers of a channel's state and of a user's in a
    /// channel keep and read (issues 404, 658).
    states: Arc<dyn StateStore>,
    histories: Arc<dyn HistoryStore>,
    agents: Arc<LiveRegistry<AgentId, AgentController>>,
    personalities: LiveRegistry<PersonalityId, LivePersonality>,
    users: Arc<LiveRegistry<UserId, UserController>>,
    workspaces: Arc<LiveRegistry<WorkspaceId, WorkspaceController>>,
    projects: Arc<LiveRegistry<ProjectId, ProjectController>>,
    /// The writers of the sessions' and the channels' documents (issue 658), each held by whoever
    /// runs or changes it, and made anew once nobody does. They follow no change announced: where
    /// the session runs, they are its one writer, and they take the document over as it starts.
    sessions: LiveRegistry<SessionId, SessionController>,
    channels: LiveRegistry<ChannelId, ChannelController>,
    /// The writers of the channels' states (issue 658), each held by whoever writes or runs its
    /// channel, and loaded anew once nobody does. Changed by nobody else in this instance, they
    /// follow no change announced.
    channel_states: LiveRegistry<ChannelId, ChannelStateController>,
    /// The writers of the users' states in channels (issue 658), kept as the channels' are.
    user_channel_states: LiveRegistry<(UserId, ChannelId), UserChannelStateController>,
    /// The task that takes announced changes into the live agent, user,
    /// workspace and project controllers, started with the first of them.
    follower: OnceLock<()>,
}

impl ControllerManager {
    /// The manager of the controllers of the documents in `stores`, announcing on `event_bus` and
    /// asking `policies`; the workspaces' files lie in `storages`, the states and histories of
    /// channels in the stores of `persistence`, and the groups of participants follow sessions,
    /// channels and projects by the companion `groups` hands out
    /// (`GroupManager::participant_groups`); what the documents' writing asks of the groups their
    /// access lists name and of the users their members are, `groups` and `users` tell.
    pub fn new(
        stores: EntityStores,
        event_bus: Arc<EventBus>,
        policies: &Policies,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
        persistence: &Persistence,
        groups: &Arc<GroupManager>,
        users: &Arc<UserManager>,
    ) -> Self {
        Self {
            participants: groups.participant_groups(),
            named_groups: Arc::<GroupManager>::clone(groups),
            named_users: Arc::<UserManager>::clone(users),
            stores,
            event_bus,
            policies: policies.clone(),
            storages,
            states: persistence.state_store(),
            histories: persistence.history_store(),
            agents: Default::default(),
            personalities: Default::default(),
            users: Default::default(),
            workspaces: Default::default(),
            projects: Default::default(),
            sessions: Default::default(),
            channels: Default::default(),
            channel_states: Default::default(),
            user_channel_states: Default::default(),
            follower: OnceLock::new(),
        }
    }

    /// The controller of `session` in this instance (issues 658, 659): the one that lives - held by
    /// a loop of an earlier run, say - with `session` taken over as it now stands
    /// (`LiveDocument::take_over`), or one made of it; for a session as it starts here, or is
    /// changed while it does not run (issue 659). Not `LiveRegistry::read_anew`, whose renewing is
    /// synchronous: taking a document over waits for a change under way, which the registry is not
    /// held for.
    pub(crate) async fn session_controller(&self, session: Session) -> Arc<SessionController> {
        let made = || async {
            let event_bus = Arc::<EventBus>::clone(&self.event_bus);
            Ok::<_, Infallible>(SessionController::new(
                session.clone(),
                event_bus,
                &self.stores,
                Arc::clone(&self.named_groups),
                Arc::clone(self.policies.access_policy()),
                Arc::clone(&self.participants),
            ))
        };
        let Ok(controller) = self.sessions.get_or_load(session.id, made).await;
        controller.take_over(session).await;
        controller
    }

    /// The controller of `channel` in this instance, as `session_controller` gives a session's: as
    /// the channel starts here, or is changed while it does not run.
    pub(crate) async fn channel_controller(&self, channel: Channel) -> Arc<ChannelController> {
        let made = || async {
            let event_bus = Arc::<EventBus>::clone(&self.event_bus);
            let policies = &self.policies;
            let made = ChannelController::new(
                channel.clone(),
                event_bus,
                &self.stores,
                Arc::clone(&self.named_groups),
                policies,
                Arc::clone(&self.participants),
            );
            Ok::<_, Infallible>(made)
        };
        let Ok(controller) = self.channels.get_or_load(channel.id, made).await;
        controller.take_over(channel).await;
        controller
    }

    /// The controller of the state of the channel whose document `channel` holds, in this
    /// instance (issue 658): the one that lives - held by the running channel -, or loaded from the
    /// store if none does, once however many ask at the same time. The channel's controller is the
    /// one of the instance (`channel_controller`), which it announces through.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn channel_state_controller(
        &self,
        channel: &Arc<ChannelController>,
    ) -> StoreResult<Arc<ChannelStateController>> {
        let id = channel.id();
        let states = Arc::clone(&self.states);
        let channel = Arc::clone(channel);
        self.channel_states.get_or_load(id, || ChannelStateController::load(states, channel)).await
    }

    /// What `read` reads of the state of channel `id`: of its controller where one lives in this
    /// instance - held by the running channel, or by a procedure changing it -, else of the state
    /// as its document is stored with what its history's fold keeps, its history not loaded
    /// (`StateStore::get_document`), a channel's new state if none is (issue 659). Keeps no
    /// controller and writes nothing: what a view or an agent's runtime reads, whether the channel
    /// runs or not, starting nothing.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn read_channel_state<R>(
        &self,
        id: ChannelId,
        read: impl FnOnce(&ChannelState) -> R,
    ) -> StoreResult<R> {
        if let Some(live) = self.channel_states.live(&id).await {
            return Ok(live.read(read).await);
        }
        let stored = self.states.get_document::<ChannelState>(id).await?;
        Ok(read(&stored.unwrap_or_else(|| ChannelState::new(id))))
    }

    /// Whether agent `id` exists - neither deleted nor purged -, asked of the agents' store rather
    /// than of the controllers: the instance keeps the controller of an agent while an actor of it
    /// runs, also once it was deleted (issue 314).
    ///
    /// # Errors
    /// Whatever the store reports but that there is none.
    pub(crate) async fn agent_exists(&self, id: AgentId) -> StoreResult<bool> {
        Ok(self.stores.agents.get(&SecurityContext::system(), id).await.optional()?.is_some())
    }

    /// The controller of agent `id` in this instance (`live_agent`), handed out to `ctx` only if
    /// it may read the agent, as its store asks it (`require_readable`, issue 659): whoever holds a
    /// controller may read through it, and changes through it what its setters let them.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the agent no longer exists, and equally if `ctx` may not read it;
    /// whatever else the store reports.
    pub async fn agent_controller(
        &self,
        ctx: &SecurityContext,
        id: AgentId,
    ) -> StoreResult<Arc<AgentController>> {
        let agent = self.live_agent(id).await?;
        self.require_readable(ctx, &*agent.load()).await?;
        Ok(agent)
    }

    /// The controller of agent `id` in this instance: the one its actors hold, or loaded from the
    /// store if none does - once, however many ask at the same time -, read as the kernel: what
    /// `agent_controller` hands out, and what the kernel reads of an agent itself - its name, its
    /// attributes, the owner of one it builds an actor of.
    async fn live_agent(&self, id: AgentId) -> StoreResult<Arc<AgentController>> {
        self.start_follower();
        self.agents
            .get_or_load(id, || async {
                let agent = self.stores.agents.get(&SecurityContext::system(), id).await?;
                // Its owner's roles are what it acts with (issue 304): an owner who
                // is gone leaves it none.
                let owner = match agent.owner() {
                    Some(owner) => self.live_user(owner).await.optional()?,
                    None => None,
                };
                let event_bus = Arc::<EventBus>::clone(&self.event_bus);
                let policy = Arc::clone(self.policies.access_policy());
                let groups = Arc::clone(&self.named_groups);
                Ok(AgentController::new(agent, owner, event_bus, &self.stores, groups, policy))
            })
            .await
    }

    /// Personality `id` as this instance holds it live, kept like the agents' (`live_agent`):
    /// what the actors of its agents are built from and answer by (issue 406). Personalities are
    /// changed in the store, and no change of one is announced: the personality is read as stored
    /// now every time it is asked for, and taken over into the copy that lives, for every running
    /// agent of it.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the personality no longer exists - the copy that lives, if one
    /// does, then keeps it as it was for the agents that run -, or whatever else the store reports.
    pub(crate) async fn live_personality(
        &self,
        id: PersonalityId,
    ) -> StoreResult<Arc<LivePersonality>> {
        let system = SecurityContext::system();
        let read = self.stores.personalities.get(&system, id);
        self.personalities
            .read_anew(id, read, LivePersonality::new, LivePersonality::take_over)
            .await
    }

    /// The controller of user `id` in this instance (`live_user`), handed out to `ctx` only if it
    /// may read their profile, as `agent_controller` hands an agent's out: the user themselves.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user no longer exists, and equally if `ctx` may not read
    /// their profile; whatever else the store reports.
    pub async fn user_controller(
        &self,
        ctx: &SecurityContext,
        id: UserId,
    ) -> StoreResult<Arc<UserController>> {
        let user = self.live_user(id).await?;
        // The user's record is the system's; their profile, which the controller holds with it,
        // is theirs (issue 176).
        self.require_readable(ctx, &*user.profile()).await?;
        Ok(user)
    }

    /// The controller of user `id` in this instance, kept as `live_agent` keeps an agent's: what
    /// `user_controller` hands out, and what the kernel reads of a user itself - their name, their
    /// roles.
    async fn live_user(&self, id: UserId) -> StoreResult<Arc<UserController>> {
        self.start_follower();
        self.users
            .get_or_load(id, || async {
                let (user, profile) = UserController::load_stored(
                    self.stores.users.as_ref(),
                    self.stores.user_profiles.as_ref(),
                    id,
                )
                .await?;
                Ok(UserController::new(
                    user,
                    profile,
                    Arc::<EventBus>::clone(&self.event_bus),
                    &self.stores,
                ))
            })
            .await
    }

    /// The controller of the state of user `user` in channel `channel`, in this instance (issue
    /// 658): the one that lives, or loaded from the store if none does, like
    /// `channel_state_controller`. Handed out to that user alone (issue 659): the state has no
    /// attributes to ask by. What is asked of it, it asks of whoever asks.
    ///
    /// # Errors
    /// `StoreError::NotFound` for anyone else; whatever the store reports.
    pub async fn user_channel_state_controller(
        &self,
        ctx: &SecurityContext,
        user: UserId,
        channel: ChannelId,
    ) -> StoreResult<Arc<UserChannelStateController>> {
        // Of nobody else: it has no attributes to ask by.
        if ctx.caller_id != ActorId::User(user) {
            let id = format!("{user} in channel {channel}");
            return Err(StoreError::NotFound { entity: UserChannelState::KIND.name(), id });
        }
        self.user_channel_states
            .get_or_load((user, channel), || {
                let states = Arc::clone(&self.states);
                let channels = Arc::clone(&self.stores.channels);
                let histories = Arc::clone(&self.histories);
                UserChannelStateController::load(user, channel, states, channels, histories)
            })
            .await
    }

    /// What `read` reads of the state of user `user` in channel `channel`, as `read_channel_state`
    /// reads a channel's: of its controller where one lives in this instance - held by whoever
    /// marks what they read (`UserChannelStateController::mark_read`) -, once a change under way is
    /// stored, else as stored, an empty one if none is. Keeps no controller and writes nothing:
    /// what a view reads.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn read_user_channel_state<R>(
        &self,
        user: UserId,
        channel: ChannelId,
        read: impl FnOnce(&UserChannelState) -> R,
    ) -> StoreResult<R> {
        if let Some(live) = self.user_channel_states.live(&(user, channel)).await {
            return Ok(live.read(read).await);
        }
        let stored = self.states.get::<UserChannelState>((user, channel)).await?;
        Ok(read(&stored.unwrap_or_default()))
    }

    /// The controller of workspace `id` in this instance, kept as `live_agent` keeps an agent's:
    /// with its storage, if that is still configured. Handed out to `ctx` only if it may read the
    /// workspace, as `agent_controller` hands an agent's out; whoever changes or uses the
    /// workspace through it is asked as they do.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the workspace no longer exists, and equally if `ctx` may not read
    /// it; whatever else the store reports.
    pub async fn workspace_controller(
        &self,
        ctx: &SecurityContext,
        id: WorkspaceId,
    ) -> StoreResult<Arc<WorkspaceController>> {
        self.start_follower();
        let workspace = self
            .workspaces
            .get_or_load(id, || async {
                let workspace = self.stores.workspaces.get(&SecurityContext::system(), id).await?;
                let storage = self.storages.get(&workspace.storage).cloned();
                Ok::<_, StoreError>(WorkspaceController::new(
                    workspace,
                    storage,
                    Arc::<EventBus>::clone(&self.event_bus),
                    &self.stores,
                    Arc::clone(&self.named_groups),
                    &self.policies,
                ))
            })
            .await?;
        self.require_readable(ctx, &*workspace.load()).await?;
        Ok(workspace)
    }

    /// The controller of project `id` in this instance, like `workspace_controller`: handed out to
    /// `ctx` only if it may read the project; whoever changes the project through it is asked as
    /// they do.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the project no longer exists, and equally if `ctx` may not read
    /// it; whatever else the store reports.
    pub async fn project_controller(
        &self,
        ctx: &SecurityContext,
        id: ProjectId,
    ) -> StoreResult<Arc<ProjectController>> {
        self.start_follower();
        let project = self
            .projects
            .get_or_load(id, || async {
                let project = self.stores.projects.get(&SecurityContext::system(), id).await?;
                Ok::<_, StoreError>(ProjectController::new(
                    project,
                    Arc::<EventBus>::clone(&self.event_bus),
                    &self.stores,
                    Arc::clone(&self.named_groups),
                    Arc::clone(&self.named_users),
                    Arc::clone(self.policies.access_policy()),
                    Arc::<ParticipantGroups>::clone(&self.participants),
                ))
            })
            .await?;
        self.require_readable(ctx, &*project.load()).await?;
        Ok(project)
    }

    /// The controller of team `id` (issue 677), handed out to `ctx` only if it reaches the team -
    /// read and cleared for, as the views reach it -, made anew at every hand-out, since nothing
    /// of a team is live; whoever changes the team through it is asked as they do.
    ///
    /// # Errors
    /// `NotFound` if there is no such group, and equally if `ctx` does not reach it; `NotATeam`
    /// for a group that is no team, which changes with what it belongs to; whatever else the store
    /// reports.
    pub async fn team_controller(
        &self,
        ctx: &SecurityContext,
        id: GroupId,
    ) -> GroupResult<TeamController> {
        let team = self.stores.groups.get(ctx, id).await?;
        if !team.is_team() {
            return Err(GroupError::NotATeam(id));
        }
        let events: Arc<dyn EventPublisher> = Arc::<EventBus>::clone(&self.event_bus);
        let document = StoredDocument::new(
            &team,
            Arc::clone(&self.stores.groups),
            Arc::clone(&self.named_groups),
            Arc::clone(self.policies.access_policy()),
            events,
        );
        Ok(TeamController::new(document, Arc::clone(&self.named_users)))
    }

    /// Nothing if `ctx` may read `document`, held by a controller about to be handed out, as its
    /// store asks it (`caelumora_store::require_readable`, issue 659) - at every hand-out, also of
    /// one that lives already; not found otherwise, as the store answers.
    async fn require_readable<T: Stored>(
        &self,
        ctx: &SecurityContext,
        document: &T,
    ) -> StoreResult<()> {
        caelumora_store::require_readable(&self.policies, ctx, document).await
    }

    /// The name `actor` is shown with: its fixed one (`ActorId::fixed_name`),
    /// or its user's or agent's current one, from the controller this
    /// instance shares - an actor that runs holds it already.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user or agent no longer exists, or
    /// whatever else the store reports.
    async fn actor_name(&self, actor: ActorId) -> StoreResult<String> {
        match actor {
            ActorId::User(id) => Ok(self.live_user(id).await?.username()),
            ActorId::Agent(id) => Ok(self.live_agent(id).await?.name()),
            other => Ok(other.fixed_name().unwrap_or_default().to_string()),
        }
    }

    /// How the channel `channel` speaks in the name of `context`'s caller, in `thread`: its
    /// announcements' context (`ChannelAnswering::in_channel`), the caller named as `named` names
    /// them - for its running loop and for a procedure recording in it while it does not run
    /// alike (issue 659).
    pub(crate) async fn answering(
        &self,
        channel: &Channel,
        context: &SecurityContext,
        thread: ThreadId,
    ) -> Answering {
        let name = self.named(context.caller_id).await;
        Answering::in_channel(channel.session_id, channel.id, name, context).in_thread(thread)
    }

    /// What `actor` is called, as the kernel names whoever it announces something in the name of
    /// (`actor_name`); its id if it cannot be named, which is logged.
    pub(crate) async fn named(&self, actor: ActorId) -> String {
        self.actor_name(actor).await.unwrap_or_else(|e| {
            warn!("Cannot name {}: {}", actor, e);
            actor.to_string()
        })
    }

    /// Starts the task that has the live controllers of agents, users, workspaces and projects read
    /// their documents anew on the changes announced about them (`follower::follow`) - once per
    /// instance, not once per session that uses them, and the one place where changes made in other
    /// instances will arrive. Started before the first controller is loaded, so that nothing
    /// announced after loading is missed; an event that arrives while a controller is being loaded
    /// waits for it, since the registry is locked meanwhile.
    fn start_follower(&self) {
        self.follower.get_or_init(|| {
            let events = self.event_bus.subscribe_all().into_receiver();
            let registries: Vec<Arc<dyn Follows>> = vec![
                Arc::clone(&self.agents) as Arc<dyn Follows>,
                Arc::clone(&self.users) as Arc<dyn Follows>,
                Arc::clone(&self.workspaces) as Arc<dyn Follows>,
                Arc::clone(&self.projects) as Arc<dyn Follows>,
            ];
            follower::follow(events, registries);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::owner_context;
    use crate::lifecycle::Lifecycle;
    use caelumora_api::error::StorageGone;
    use caelumora_api::workspace::WorkspaceError;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, Personality, PersonalityId};
    use caelumora_domain::approval::ApproverId;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::event::GlobalEvent;
    use caelumora_domain::project::Project;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{AclEntry, Grant, SecurityAttributes, Subject};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{User, UserProfile};
    use caelumora_domain::value::language::Language;
    use caelumora_domain::value::name::{Name, ScopedName};
    use caelumora_domain::workspace::Workspace;
    use caelumora_security::Policies;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::Persistence;
    use std::time::Duration;
    use tokio::time;

    fn manager() -> (Persistence, Arc<EventBus>, ControllerManager) {
        manager_with(&Policies::permitting_all())
    }

    /// A manager over stores in memory, opened by `policies`.
    fn manager_with(policies: &Policies) -> (Persistence, Arc<EventBus>, ControllerManager) {
        let store = Persistence::in_memory();
        let bus = Arc::new(EventBus::new(policies));
        let stores = EntityStores::open(&store, policies).unwrap();
        let events = Arc::<EventBus>::clone(&bus);
        let lifecycle =
            Lifecycle::new(&stores.groups, events, Arc::clone(policies.access_policy()));
        let groups = Arc::new(GroupManager::new(Arc::new(lifecycle)));
        let users = Arc::new(UserManager::new(Vec::new(), Arc::clone(&stores.users), Arc::new(())));
        let manager = ControllerManager::new(
            stores,
            Arc::clone(&bus),
            policies,
            Default::default(),
            &store,
            &groups,
            &users,
        );
        (store, bus, manager)
    }

    /// Issue 659: a shared controller is handed out only to whom may read its document, as its
    /// store asks it - at every hand-out, also of one that lives already -, and a user's state in a
    /// channel to that user alone; anyone else finds none.
    #[tokio::test]
    async fn a_controller_is_handed_out_to_whom_may_read_its_document() {
        use caelumora_security::OwnershipPolicy;

        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let (store, _, manager) = manager_with(&policies);
        let stranger = acting(ActorId::User(UserId::new()));
        let not_found = |found: StoreResult<_>| matches!(found, Err(StoreError::NotFound { .. }));

        let agent = agent_in(&store).await;
        let owner = acting(agent.security_attributes.owner_id);
        assert!(manager.agent_controller(&owner, agent.id).await.is_ok(), "its owner reads it");
        assert!(
            not_found(manager.agent_controller(&stranger, agent.id).await.map(drop)),
            "a stranger finds none, though it lives"
        );
        let workspace = workspace_in(&store, "main").await;
        let owner = acting(workspace.security_attributes.owner_id);
        assert!(not_found(manager.workspace_controller(&stranger, workspace.id).await.map(drop)));
        assert!(manager.workspace_controller(&owner, workspace.id).await.is_ok());
        assert!(
            not_found(manager.workspace_controller(&stranger, workspace.id).await.map(drop)),
            "nor once it lives"
        );
        let project = project_in(&store).await;
        let owner = acting(project.security_attributes.owner_id);
        assert!(manager.project_controller(&owner, project.id).await.is_ok());
        assert!(not_found(manager.project_controller(&stranger, project.id).await.map(drop)));

        let user = user_in(&store).await;
        let themselves = acting(ActorId::User(user.id));
        assert!(manager.user_controller(&themselves, user.id).await.is_ok(), "their profile");
        assert!(not_found(manager.user_controller(&stranger, user.id).await.map(drop)));
        let channel = ChannelId::new();
        let states = |ctx| manager.user_channel_state_controller(ctx, user.id, channel);
        assert!(states(&themselves).await.is_ok(), "their state in a channel");
        assert!(not_found(states(&stranger).await.map(drop)), "of nobody else");
    }

    /// Issue 659: what a view reads of a user's state in a channel is the controller's where one
    /// lives - even where the store holds another, written past it - and else as stored; reading
    /// keeps no controller.
    #[tokio::test]
    async fn a_users_state_in_a_channel_is_read_of_its_controller_where_one_lives() {
        use caelumora_domain::chain::Position;
        use caelumora_domain::channel::ThreadId;
        use caelumora_domain::message::MessageId;
        use caelumora_domain::user::{ReadMark, UserChannelState};
        let (store, _, manager) = manager();
        let (user, channel) = (UserId::new(), ChannelId::new());
        let line = ThreadId::line(channel);
        let read = |state: &UserChannelState| state.read_in(line).map(|mark| mark.message);
        let marked = |message| {
            let mut state = UserChannelState::default();
            state.read_up_to(line, ReadMark { position: Position::START.next(), message });
            state
        };
        let (first, second) = (MessageId::new(), MessageId::new());
        let states = store.state_store();
        states.put((user, channel), &mut marked(first)).await.unwrap();

        let live = manager
            .user_channel_state_controller(&acting(ActorId::User(user)), user, channel)
            .await
            .unwrap();
        states.put((user, channel), &mut marked(second)).await.unwrap();
        let of_live = manager.read_user_channel_state(user, channel, read).await.unwrap();
        assert_eq!(of_live, Some(first), "the controller's, not what was written past it");
        drop(live);
        let as_stored = manager.read_user_channel_state(user, channel, read).await.unwrap();
        assert_eq!(as_stored, Some(second), "as stored once none lives");
        let third = MessageId::new();
        states.put((user, channel), &mut marked(third)).await.unwrap();
        let again = manager.read_user_channel_state(user, channel, read).await.unwrap();
        assert_eq!(again, Some(third), "reading kept no controller");
    }

    /// What `actor` does, for itself.
    fn acting(actor: ActorId) -> SecurityContext {
        SecurityContext::new(actor)
    }

    async fn agent_in(store: &Persistence) -> Agent {
        stored_agent(
            &EntityStores::open(store, &Policies::permitting_all()).unwrap(),
            "helper",
            make_personality("plain"),
            ActorId::User(UserId::new()),
        )
        .await
    }

    async fn user_in(store: &Persistence) -> User {
        let mut user = make_user("alice");
        EntityStores::open(store, &Policies::permitting_all())
            .unwrap()
            .users
            .create(&SecurityContext::system(), &mut user)
            .await
            .unwrap();
        user
    }

    /// A workspace of a user of its own, in the storage named `storage`.
    async fn workspace_in(store: &Persistence, storage: &str) -> Workspace {
        let owner = UserId::new();
        let mut workspace = Workspace::new(
            ScopedName::new("docs", Scope::UserScope { user_id: owner }).unwrap(),
            storage,
            Default::default(),
            ActorId::User(owner),
        );
        EntityStores::open(store, &Policies::permitting_all())
            .unwrap()
            .workspaces
            .create(&SecurityContext::system(), &mut workspace)
            .await
            .unwrap();
        workspace
    }

    /// A project of a user of its own.
    async fn project_in(store: &Persistence) -> Project {
        let owner = UserId::new();
        let mut project = Project::new(
            ScopedName::new("report", Scope::UserScope { user_id: owner }).unwrap(),
            ActorId::User(owner),
        );
        EntityStores::open(store, &Policies::permitting_all())
            .unwrap()
            .projects
            .create(&SecurityContext::system(), &mut project)
            .await
            .unwrap();
        project
    }

    #[tokio::test]
    async fn an_actor_is_named_by_its_entity_or_by_what_it_is() {
        let (store, _, manager) = manager();
        let (agent, user) = (agent_in(&store).await, user_in(&store).await);
        let approver = ActorId::Approver(ApproverId::new());

        let mut names = Vec::new();
        for actor in [ActorId::User(user.id), ActorId::Agent(agent.id), approver, ActorId::System] {
            names.push(manager.actor_name(actor).await.unwrap());
        }

        assert_eq!(names, ["alice", "helper", "Approver", "system"]);
        assert!(
            matches!(
                manager.actor_name(ActorId::User(UserId::new())).await,
                Err(StoreError::NotFound { .. })
            ),
            "a user who does not exist has no name"
        );
    }

    /// Waits until `done` holds, as the follower works in a task of its own.
    async fn eventually(done: impl Fn() -> bool) {
        time::timeout(Duration::from_secs(2), async {
            while !done() {
                time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("in time");
    }

    /// Issue 502: changes whose announcements the follower lost are read
    /// again as stored, into every live controller.
    #[tokio::test]
    async fn changes_whose_announcements_were_lost_are_read_again() {
        let (store, bus, manager) = manager();
        let agent = agent_in(&store).await;
        let user = user_in(&store).await;
        let workspace = workspace_in(&store, "main").await;
        let project = project_in(&store).await;
        let agents = manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap();
        let users = manager.user_controller(&SecurityContext::system(), user.id).await.unwrap();
        let workspaces =
            manager.workspace_controller(&SecurityContext::system(), workspace.id).await.unwrap();
        let projects =
            manager.project_controller(&SecurityContext::system(), project.id).await.unwrap();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();

        // Changed in the store, as elsewhere, and not announced here.
        let mut renamed = agent.clone();
        renamed.name.name = Name::new("renamed").unwrap();
        stores.agents.update(&system, &mut renamed).await.unwrap();
        let mut promoted = user.clone();
        promoted.roles = vec![RoleId::new()];
        stores.users.update(&system, &mut promoted).await.unwrap();
        let mut profile = UserProfile::new(user.id, None);
        profile.preferred_language = Language::optional(Some("de")).unwrap();
        stores.user_profiles.create(&system, &mut profile).await.unwrap();
        let mut notes = workspace.clone();
        notes.name.name = Name::new("notes").unwrap();
        stores.workspaces.update(&system, &mut notes).await.unwrap();
        let mut annual = project.clone();
        annual.name.name = Name::new("annual").unwrap();
        stores.projects.update(&system, &mut annual).await.unwrap();
        // Published before the follower runs again: it falls behind.
        bus.publish_past_capacity(&GlobalEvent::created::<Session>(&SessionId::new()));

        eventually(|| {
            agents.name() == "renamed"
                && users.load().roles == promoted.roles
                && users.profile().preferred_language == profile.preferred_language
                && workspaces.load().name.name.as_str() == "notes"
                && projects.load().name.name.as_str() == "annual"
        })
        .await;
    }

    #[tokio::test]
    async fn an_agent_and_a_user_have_one_controller_in_the_instance_while_it_is_used() {
        let (store, _, manager) = manager();
        let (agent, user) = (agent_in(&store).await, user_in(&store).await);

        let first = manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap();
        assert!(
            Arc::ptr_eq(
                &first,
                &manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap()
            ),
            "every session gets the same agent controller"
        );
        assert!(
            Arc::ptr_eq(
                &manager.user_controller(&SecurityContext::system(), user.id).await.unwrap(),
                &manager.user_controller(&SecurityContext::system(), user.id).await.unwrap()
            ),
            "and the same user controller"
        );

        // Nobody uses it any more: the next one is loaded again, as stored now.
        drop(first);
        let mut renamed = agent.clone();
        renamed.name.name = Name::new("renamed").unwrap();
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .agents
            .update(&SecurityContext::system(), &mut renamed)
            .await
            .unwrap();
        assert_eq!(
            manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap().name(),
            "renamed"
        );

        let gone = manager.agent_controller(&SecurityContext::system(), AgentId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "an agent that does not exist has none, got {gone:?}"
        );
    }

    /// Issue 658: a session and a channel have one controller in the instance while it is used,
    /// which takes over the document whoever asks for it gives - as one that lives on from an
    /// earlier run begins from the document as it is now -, but not a copy older than its own; and
    /// a new one once nobody uses it.
    #[tokio::test]
    async fn a_session_and_a_channel_have_one_controller_in_the_instance_while_it_is_used() {
        let (store, _, manager) = manager();
        let session = bare_session(SessionId::new());
        assert!(
            Arc::ptr_eq(
                &manager.session_controller(session.clone()).await,
                &manager.session_controller(session).await
            ),
            "one session controller"
        );
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        let mut channel = make_channel(SessionId::new(), "main");
        stores.channels.create(&system, &mut channel).await.unwrap();
        let earlier = manager.channel_controller(channel.clone()).await;
        let mut renamed = Channel { name: Name::new("renamed").unwrap(), ..channel.clone() };
        stores.channels.update(&system, &mut renamed).await.unwrap();

        let now = manager.channel_controller(renamed).await;
        assert!(Arc::ptr_eq(&earlier, &now), "one channel controller");
        assert_eq!(now.name().to_string(), "renamed", "with the document given");
        drop(manager.channel_controller(channel.clone()).await);
        assert_eq!(now.name().to_string(), "renamed", "an older copy sets nothing back");

        // Nobody uses it any more: the next one is made of what is given.
        drop((earlier, now));
        assert_eq!(manager.channel_controller(channel).await.name().to_string(), "main");
    }

    /// Issue 406: the actors of a personality's agents answer from one copy
    /// of it, which takes in what is stored whenever the controller is asked
    /// for.
    #[tokio::test]
    async fn a_personality_has_one_controller_in_the_instance_while_it_is_used() {
        let (store, _, manager) = manager();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let agent = agent_in(&store).await;
        let system = SecurityContext::system();

        let first = manager.live_personality(agent.personality_id).await.unwrap();
        assert!(
            Arc::ptr_eq(&first, &manager.live_personality(agent.personality_id).await.unwrap()),
            "every agent of it gets the same copy"
        );

        let mut narrowed = Personality::clone(&first.load());
        narrowed.roles = Some(vec![RoleId::new()]);
        stores.personalities.update(&system, &mut narrowed).await.unwrap();
        assert_eq!(first.load().roles, None, "not taken in by itself");
        manager.live_personality(agent.personality_id).await.unwrap();
        assert_eq!(
            first.load().roles,
            narrowed.roles,
            "taken in when asked for, for all that hold it"
        );

        stores
            .personalities
            .delete(&system, agent.personality_id, &Removal::now(system.caller_id))
            .await
            .unwrap();
        let deleted = manager.live_personality(agent.personality_id).await;
        assert!(
            matches!(deleted, Err(StoreError::NotFound { .. })),
            "a deleted one is not handed out, got {deleted:?}"
        );
        assert_eq!(first.load().roles, narrowed.roles, "but kept for those that hold it");

        let gone = manager.live_personality(PersonalityId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a personality that does not exist has none, got {gone:?}"
        );
    }

    #[tokio::test]
    async fn announced_changes_reach_the_live_controllers() {
        let (store, bus, manager) = manager();
        let (agent, user) = (agent_in(&store).await, user_in(&store).await);
        let agents_controller =
            manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap();
        let users_controller =
            manager.user_controller(&SecurityContext::system(), user.id).await.unwrap();

        // Stored and announced, as another instance, or whoever changes users, would - the
        // profile first, alone, so that its own announcement is seen to reach the user's.
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        let mut profile = UserProfile::new(user.id, None);
        profile.preferred_language = Language::optional(Some("de")).unwrap();
        stores.user_profiles.create(&system, &mut profile).await.unwrap();
        bus.publish(
            GlobalEvent::updated::<UserProfile>(&user.id, &profile),
            SecurityAttributes::systems(),
        );
        eventually(|| users_controller.profile().preferred_language == profile.preferred_language)
            .await;

        let mut renamed = Agent::clone(&agents_controller.load());
        renamed.name.name = Name::new("from elsewhere").unwrap();
        stores.agents.update(&system, &mut renamed).await.unwrap();
        let mut renamed = User::clone(&users_controller.load());
        renamed.username = Name::new("alice b.").unwrap();
        stores.users.update(&system, &mut renamed).await.unwrap();
        let elsewhere = Name::new("from elsewhere").unwrap();
        bus.publish(
            GlobalEvent::renamed::<Agent>(&agent.id, &elsewhere),
            SecurityAttributes::systems(),
        );
        let alice_b = Name::new("alice b.").unwrap();
        bus.publish(
            GlobalEvent::renamed::<User>(&user.id, &alice_b),
            SecurityAttributes::systems(),
        );
        eventually(|| {
            agents_controller.name() == "from elsewhere"
                && users_controller.username() == "alice b."
        })
        .await;
    }

    #[tokio::test]
    async fn a_change_made_here_is_not_undone_when_its_announcement_comes_back() {
        let (store, _, manager) = manager();
        let agent = agent_in(&store).await;
        let controller =
            manager.agent_controller(&SecurityContext::system(), agent.id).await.unwrap();

        controller.set_name(&SecurityContext::system(), "first").await.unwrap();
        controller.set_name(&SecurityContext::system(), "second").await.unwrap();
        // Both announcements come back through the follower, which reads
        // the agent anew as stored each time: the last name stays.
        time::sleep(Duration::from_millis(50)).await;
        assert_eq!(controller.name(), "second");
    }

    /// A workspace has one controller in the instance, however many use it
    /// (issue 344); a change made elsewhere reaches it as stored - an access
    /// list too, which its announcement does not carry.
    #[tokio::test]
    async fn a_workspace_has_one_controller_which_takes_over_what_was_changed_elsewhere() {
        let (store, bus, manager) = manager();
        let workspace = workspace_in(&store, "main").await;
        let controller =
            manager.workspace_controller(&SecurityContext::system(), workspace.id).await.unwrap();
        assert!(
            Arc::ptr_eq(
                &controller,
                &manager
                    .workspace_controller(&SecurityContext::system(), workspace.id)
                    .await
                    .unwrap()
            ),
            "every session gets the same one"
        );

        // As another instance would change it: stored, then announced.
        let mut changed = workspace.clone();
        changed.name.name = Name::new("notes").unwrap();
        changed.security_attributes.acl = vec![AclEntry {
            subject: Subject::Actor(ActorId::User(UserId::new())),
            grant: Grant::Read,
        }];
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .workspaces
            .update(&SecurityContext::system(), &mut changed)
            .await
            .unwrap();
        bus.publish(
            GlobalEvent::access_changed::<Workspace>(&workspace.id),
            SecurityAttributes::systems(),
        );

        eventually(|| {
            controller.load().name.name.as_str() == "notes"
                && controller.load().security_attributes.acl.len() == 1
        })
        .await;
        let gone =
            manager.workspace_controller(&SecurityContext::system(), WorkspaceId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a workspace that does not exist has none, got {gone:?}"
        );
    }

    /// A project has one controller in the instance, however many sessions lie in it (issue
    /// 467); a change made elsewhere reaches it as stored - an access list too.
    #[tokio::test]
    async fn a_project_has_one_controller_which_takes_over_what_was_changed_elsewhere() {
        let (store, bus, manager) = manager();
        let project = project_in(&store).await;
        let controller =
            manager.project_controller(&SecurityContext::system(), project.id).await.unwrap();
        assert!(
            Arc::ptr_eq(
                &controller,
                &manager.project_controller(&SecurityContext::system(), project.id).await.unwrap()
            ),
            "every session gets the same one"
        );

        let mut changed = project.clone();
        changed.name.name = Name::new("annual").unwrap();
        changed.security_attributes.acl = vec![AclEntry {
            subject: Subject::Actor(ActorId::User(UserId::new())),
            grant: Grant::Read,
        }];
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .projects
            .update(&SecurityContext::system(), &mut changed)
            .await
            .unwrap();
        bus.publish(
            GlobalEvent::access_changed::<Project>(&project.id),
            SecurityAttributes::systems(),
        );

        eventually(|| {
            controller.load().name.name.as_str() == "annual"
                && controller.load().security_attributes.acl == changed.security_attributes.acl
        })
        .await;
        let gone = manager.project_controller(&SecurityContext::system(), ProjectId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a project that does not exist has none, got {gone:?}"
        );
    }

    /// A workspace whose storage was removed from the configuration has its controller, but no
    /// files: its storage is gone, which is the server's, not that the caller named a storage
    /// unknown (issue 466).
    #[tokio::test]
    async fn a_workspace_whose_storage_is_gone_has_no_files() {
        let (store, _, manager) = manager();
        let workspace = workspace_in(&store, "removed").await;
        let controller =
            manager.workspace_controller(&SecurityContext::system(), workspace.id).await.unwrap();

        let files = controller.reader(&SecurityContext::system()).await;
        assert!(
            matches!(
                &files,
                Err(WorkspaceError::StorageGone(StorageGone(name))) if name == "removed"
            ),
            "{:?}",
            files.err()
        );
    }

    /// What is built for a user is built with their roles as they are now;
    /// for one who is gone, or an owner that is no user, with none (issue
    /// 321).
    #[tokio::test]
    async fn an_owner_builds_with_the_roles_of_now() {
        let (store, _bus, manager) = manager();
        let staff = RoleId::new();
        let mut alice = User { roles: vec![staff], ..user_in(&store).await };
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .users
            .update(&SecurityContext::system(), &mut alice)
            .await
            .unwrap();
        let hers = owner_context(&manager, ActorId::User(alice.id)).await.unwrap();
        assert_eq!(hers.principal_id, ActorId::User(alice.id));
        assert_eq!(hers.roles, [staff], "her roles");
        let gone = owner_context(&manager, ActorId::User(UserId::new())).await.unwrap();
        assert!(gone.roles.is_empty(), "a user who is gone has none");
        let system = owner_context(&manager, ActorId::System).await.unwrap();
        assert_eq!(system.principal_id, ActorId::System);
    }
}
