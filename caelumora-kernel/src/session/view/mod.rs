//! Views: the sessions, their channels and their participants, as one viewer
//! navigates them (issue 163). A view is a node the viewer stands on; its
//! methods are the edges to the next ones, and each edge asks its own
//! access question, in the viewer's name. A node is data the viewer was
//! allowed to reach; it decides nothing - an act still checks its own
//! permission when it acts (issue 80).
//!
//! What a node shows is what is stored - the documents from the
//! `EntityStore`, the agents' states from the `StateStore` - reached
//! through the running loop where there is one, which holds the truth in
//! memory and writes the store after. So one navigation serves running and
//! stopped sessions alike, and reaching a session does not start it.
//!
//! Two kinds of viewer walk the same edges by two rules. A **user** reads a
//! channel if they may read its document and are cleared for it (issues
//! 70, 133). An **agent** reads *from its channel* (`Viewer::from_place`,
//! issue 17): another channel as a whole if its channel may read it by
//! their classifications (`ConfidentialityQuestions::may_copy_information`, issue 133),
//! else in part - only what was released to it - and a channel it
//! may not read at all is one that does not exist. Its root is its own
//! session, reached through its situation (`Situation::session`); a
//! frontend's root is [`Kernel::views`](crate::kernel::Kernel::views).
//!
//! What is read as it is stored - agents, workspaces, projects, groups, session templates, a
//! plugin's skills and artifacts - is one node of a stored entity, navigated alike for every kind
//! (`entity`); sessions, channels and participants, which a running loop holds, are navigated by
//! hand. What a node calls an actor, a group or a scope it reads in the directory of names
//! (`names`), and how a channel is reached - and what an edge leads to - it decides by the rule of
//! reaching (`reach`); this module holds the root.
//!
//! The agent side is handed readers of the views (`reader`, issue 516): what of them an agent's
//! work reads - never a view, through which it would reach the policies, the managers and the
//! viewer's context.
//!
//! A node answers with a snapshot (`caelumora_domain::snapshot`, issue 80)
//! for a client that lists and offers: the node's data with its questions
//! answered at one moment.

mod agent;
mod channel;
mod context;
mod entity;
mod group;
mod names;
mod participant;
mod project;
mod reach;
mod reader;
mod session;
mod template;
#[cfg(test)]
pub(crate) mod testing;

pub use agent::AgentView;
pub use channel::{ChannelView, ParticipantView};
pub use context::{AgentContextError, AgentContextView};
pub use entity::EntityView;
pub use group::GroupView;
pub use project::ProjectView;
pub use reach::Reached;
pub(crate) use reach::{channel_reading, ReadingBasis};
pub use session::SessionView;
pub use template::TemplateView;

use crate::component::ComponentRegistry;
use crate::kernel::Kernel;
use crate::session::actor::OutboxManager;
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{ActorDirectory, ChannelStates, Participation, UserChannelStates};
use crate::session::{Found, SessionLoop, SessionRegister};
use crate::workspace::WorkspaceManager;
use caelumora_api::component::Services;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::agent::Personality;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Place;
use caelumora_domain::prompt_catalogue::PromptCatalogue;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::{find_by_name, Scope, ScopeField};
use caelumora_domain::security::Subject;
use caelumora_domain::session::{Session, SessionField, SessionId};
use caelumora_domain::snapshot::{DeletedSnapshot, PersonalitySnapshot};
use caelumora_domain::store::{StoreResult, Stored};
use caelumora_domain::value::name::{Name, NameMatch};
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::{AccessPolicy, AccessQuestions, Policies, SecurityContext, Verb};
use caelumora_store::history::HistoryStore;
use caelumora_store::transcript::TranscriptStore;
use caelumora_store::{Deleted, EntityStore, EntityStores, StateStore};
use std::fmt;
use std::fmt::Debug;
use std::iter;
use std::sync::Arc;

/// Who navigates: in whose name every edge asks its question (issue 131),
/// and - for an agent - from where.
#[derive(Debug, Clone)]
pub struct Viewer {
    context: SecurityContext,
    /// Where an agent reads from: its channel, the classification it reads
    /// at (its turn's, issue 67) and its session's privacy (issue 134) -
    /// what every `may_copy_information` it asks copies into.
    from: Option<Place>,
}

impl Viewer {
    /// A viewer who reads by what they may read: a user.
    pub fn new(context: SecurityContext) -> Self {
        Self { context, from: None }
    }

    /// A viewer who reads from a place: an agent in its channel.
    pub fn from_place(context: SecurityContext, from: Place) -> Self {
        Self { context, from: Some(from) }
    }

    pub fn context(&self) -> &SecurityContext {
        &self.context
    }

    /// Where the viewer reads from, if it reads as an agent does.
    pub fn place(&self) -> Option<&Place> {
        self.from.as_ref()
    }
}

/// Where the running sessions are: a root of views reaches a session
/// through its loop if it runs. The `SessionRegister` knows them all; the
/// views of one session alone know that one.
pub(crate) trait RunningSessions: Send + Sync {
    fn running(&self, id: SessionId) -> Option<Arc<SessionLoop>>;
}

impl RunningSessions for SessionRegister {
    fn running(&self, id: SessionId) -> Option<Arc<SessionLoop>> {
        SessionRegister::running(self, id)
    }
}

/// The one session views reach alone: an agent's, a command's issuer's.
struct OwnSession(Arc<SessionLoop>);

impl RunningSessions for OwnSession {
    fn running(&self, id: SessionId) -> Option<Arc<SessionLoop>> {
        (self.0.id() == id).then(|| Arc::clone(&self.0))
    }
}

/// The root of the navigation: every session the viewer may read. Holds the services every edge
/// uses, taken from the kernel once (issue 229). A plugin's views are an extension trait on it
/// (issue 323), built from what it opens: the `viewer` - their `context` and the place they read
/// from -, whom they are named as in access lists (`subjects`), the `access_policy` and
/// `confidentiality` policies, the kernel's `service`s - among them the plugin's manager -, the
/// nodes of its kind (`entity`, `entities`, `entities_where`, `deleted`), and what the directory
/// of names (`scope_snapshot`, `access_snapshots`) and the rule of reaching (`channel_of`,
/// `may_copy_from`, `privacy_of`) answer.
#[derive(Clone)]
pub struct Views {
    services: Services,
    policies: Policies,
    stores: EntityStores,
    states: Arc<dyn StateStore>,
    /// Where every history is read, in pages (issue 379).
    histories: Arc<dyn HistoryStore>,
    /// Where what an agent was given on an older branch of its transcript
    /// is read (issue 380).
    transcripts: Arc<dyn TranscriptStore>,
    /// The texts what an agent saw is worded with again (issue 57).
    prompts: Arc<PromptCatalogue>,
    components: Arc<ComponentRegistry>,
    /// Where a session's workspace is asked whether it may be used in a channel.
    workspaces: Arc<WorkspaceManager>,
    /// Where the participants a session names are resolved to what they are here.
    directory: ActorDirectory,
    channel_states: Arc<ChannelStates>,
    user_channel_states: Arc<UserChannelStates>,
    /// Who may be taken in, asked of the candidates of a session (issue 356).
    participation: Arc<Participation>,
    /// Where a user follows a channel through, running or not (issue 386).
    outboxes: Arc<OutboxManager>,
    /// Where the attachments of messages are read (issue 282).
    attachments: Arc<AttachmentManager>,
    running: Arc<dyn RunningSessions>,
    viewer: Viewer,
}

impl Views {
    pub(crate) fn new(kernel: &Kernel, running: Arc<dyn RunningSessions>, viewer: Viewer) -> Self {
        Self {
            services: kernel.services().clone(),
            policies: kernel.policies().clone(),
            stores: kernel.entity_stores().clone(),
            states: Arc::clone(kernel.state_store()),
            histories: Arc::clone(kernel.history_store()),
            transcripts: Arc::clone(kernel.transcript_store()),
            prompts: Arc::clone(kernel.prompts()),
            components: Arc::clone(kernel.component_builder().registry()),
            workspaces: Arc::clone(kernel.workspace_manager()),
            directory: kernel.actor_directory().clone(),
            channel_states: Arc::clone(kernel.channel_states()),
            user_channel_states: Arc::clone(kernel.user_channel_states()),
            participation: Arc::clone(kernel.participation()),
            outboxes: Arc::clone(kernel.outbox_manager()),
            attachments: Arc::clone(kernel.attachment_manager()),
            running,
            viewer,
        }
    }

    pub fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// The views that reach `session` alone - an agent's in it (issue 229), a command's issuer's -:
    /// what `SessionLoop::views` gives.
    pub(crate) fn of_own_session(
        kernel: &Kernel,
        session: Arc<SessionLoop>,
        viewer: Viewer,
    ) -> Self {
        Self::new(kernel, Arc::new(OwnSession(session)), viewer)
    }

    /// The viewer's context: in whose name every edge asks.
    pub fn context(&self) -> &SecurityContext {
        self.viewer.context()
    }

    /// The policies every edge asks, in the viewer's `context`.
    pub fn policies(&self) -> &Policies {
        &self.policies
    }

    /// The policy every edge asks, in the viewer's `context`.
    pub fn access_policy(&self) -> &Arc<dyn AccessPolicy> {
        self.policies.access_policy()
    }

    /// What may flow where, and who is cleared for what (issue 304).
    pub fn confidentiality(&self) -> &Arc<dyn ConfidentialityPolicy> {
        self.policies.confidentiality()
    }

    /// The service `T` of the kernel (`Services`) - a plugin's manager, which its views read
    /// through.
    pub fn service<T: ?Sized + Send + Sync + 'static>(&self) -> Option<&Arc<T>> {
        self.services.get::<T>()
    }

    /// The stores of the entities, one per kind (issue 323).
    pub(crate) fn stores(&self) -> &EntityStores {
        &self.stores
    }

    pub(crate) fn states(&self) -> &Arc<dyn StateStore> {
        &self.states
    }

    pub(crate) fn histories(&self) -> &Arc<dyn HistoryStore> {
        &self.histories
    }

    pub(crate) fn transcripts(&self) -> &Arc<dyn TranscriptStore> {
        &self.transcripts
    }

    /// The texts given to models (issue 57).
    pub(crate) fn prompts(&self) -> &Arc<PromptCatalogue> {
        &self.prompts
    }

    pub(crate) fn components(&self) -> &ComponentRegistry {
        &self.components
    }

    pub(crate) fn workspace_manager(&self) -> &Arc<WorkspaceManager> {
        &self.workspaces
    }

    /// Where the actors' outboxes, which outlive their runs, are kept (issue 386).
    pub(crate) fn outbox_manager(&self) -> &Arc<OutboxManager> {
        &self.outboxes
    }

    /// The users and agents the sessions name, as they are in this instance.
    fn actor_directory(&self) -> &ActorDirectory {
        &self.directory
    }

    /// What a channel's state holds, whether the channel runs or not.
    fn channel_states(&self) -> &ChannelStates {
        &self.channel_states
    }

    /// What a viewing user read of each channel.
    fn user_channel_states(&self) -> &UserChannelStates {
        &self.user_channel_states
    }

    pub(crate) fn participation(&self) -> &Participation {
        &self.participation
    }

    pub(crate) fn attachment_manager(&self) -> &Arc<AttachmentManager> {
        &self.attachments
    }

    /// Every session the viewer may read, in the order the store lists
    /// them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn sessions(&self) -> ViewResult<Vec<SessionView>> {
        self.sessions_where(&Query::all()).await
    }

    /// The sessions `query` finds that the viewer may read, in the order the
    /// store lists them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn sessions_where(
        &self,
        query: &Query<SessionField>,
    ) -> ViewResult<Vec<SessionView>> {
        let sessions = self
            .stores
            .sessions
            .list(self.viewer.context(), query)
            .await
            .map(|page| page.items)
            .map_err(|e| ViewError::failed(e, "listing the sessions"))?;
        // The store lists what the viewer may read; a running session is
        // reached through its loop.
        Ok(sessions
            .into_iter()
            .map(|session| match self.running.running(session.id) {
                Some(session_loop) => Found::Running(session_loop),
                None => Found::Stored(session),
            })
            .map(|found| SessionView::of(self.clone(), found))
            .collect())
    }

    /// Session `id`, if the viewer may read it (`GetSession`).
    ///
    /// # Errors
    /// `NotFound` if there is no such session or the viewer may not
    /// read it; `Failed` if reading it from its store failed.
    pub async fn session(&self, id: SessionId) -> ViewResult<SessionView> {
        let not_found = || ViewError::NotFound { entity: Session::KIND.name(), id: id.to_string() };
        let found = match self.running.running(id) {
            Some(session_loop) => {
                let attributes = session_loop.session().security_attributes.clone();
                if !self
                    .policies
                    .access_policy()
                    .may::<Session>(self.viewer.context(), Verb::Get, &attributes)
                    .await
                {
                    return Err(not_found());
                }
                Found::Running(session_loop)
            }
            None => Found::Stored(
                self.stores.sessions.get(self.viewer.context(), id).await.map_err(|e| {
                    if e.is_absent_or_refused() {
                        not_found()
                    } else {
                        ViewError::Failed(e.into())
                    }
                })?,
            ),
        };
        Ok(SessionView::of(self.clone(), found))
    }

    /// Channel `channel` of session `session`, if the viewer may read it, as `session` and
    /// `SessionView::channel` ask.
    ///
    /// # Errors
    /// As `session` and `SessionView::channel`: `NotFound`, `ChannelNotFound`, or `Failed`
    /// if reaching it failed.
    pub async fn channel(&self, session: SessionId, channel: ChannelId) -> ViewResult<ChannelView> {
        self.session(session).await?.channel(channel).await
    }

    /// Whether channel `channel` of session `session` lists the viewer among its participants,
    /// resting included (`ChannelView::lists`): what a frontend that follows the channel for a user
    /// asks where a run of their actor began or ended (`ChannelWatch`, issue 386). `false` if the
    /// viewer cannot read the channel, also where reading it failed.
    pub async fn listed_in(&self, session: SessionId, channel: ChannelId) -> bool {
        let viewer = self.viewer.context().caller_id;
        self.channel(session, channel).await.is_ok_and(|channel| channel.lists(viewer))
    }

    /// The personalities the viewer may read (`GetPersonality`, issue 227) -
    /// those they may make an agent of -, by name, so that every client
    /// shows them in the same order.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn personalities(&self) -> ViewResult<Vec<PersonalitySnapshot>> {
        let personalities: Vec<Personality> = self
            .stores
            .personalities
            .list(self.viewer.context(), &Query::all())
            .await
            .map(|page| page.items)
            .map_err(|e| ViewError::failed(e, "listing the personalities"))?;
        let mut listed = Vec::with_capacity(personalities.len());
        for personality in personalities {
            listed.push(PersonalitySnapshot {
                id: personality.id,
                name: personality.name.to_string(),
                scope: self.scope_snapshot(&personality.name.scope).await,
                kind: personality.kind,
                description: personality.description,
            });
        }
        listed.sort_by(|l, r| l.name.cmp(&r.name));
        Ok(listed)
    }

    /// The personality named `name` that the viewer finds from `place` (issue 178): of those of
    /// that name they may read (`GetPersonality`), the innermost seen from there - what an agent
    /// is made of by name (issue 555), by a command or a plugin's sub-agents (issue 558).
    ///
    /// # Errors
    /// `NoPersonalityNamed` if there is none they may read seen from there; `Failed` if the store
    /// cannot list them.
    pub async fn personality_named(&self, name: &Name, place: &Scope) -> ViewResult<Personality> {
        let user = self.viewer.context().principal_id.as_user_id();
        let named = Filter::all_of([
            Filter::seen_from(place, user),
            Filter::name_matching(ScopeField::Name, NameMatch::Exact(name.clone())),
        ]);
        let personalities = self
            .stores
            .personalities
            .list(self.viewer.context(), &Query::filtered(named))
            .await
            .map_err(|e| ViewError::failed(e, "finding a personality"))?
            .items;
        find_by_name(&personalities, name, place, user)
            .cloned()
            .ok_or_else(|| ViewError::NoPersonalityNamed(name.to_string()))
    }

    /// Whom an entry of an access list may name the viewer by (issues 293, 308, 221): themselves,
    /// everyone if they may be granted a right (`AccessPolicy::grantable`), their owner's roles and
    /// the teams they belong to - not those they only own -, as the policy resolves an entry. What
    /// a kind lists as shared with them by name asks the store for these; for a viewer limited to
    /// roles, an entry for one of the owner's roles names more than the policy admits, which the
    /// store decides as it lists (issue 605).
    ///
    /// # Errors
    /// `Failed` if the store cannot list their teams.
    pub async fn subjects(&self) -> ViewResult<Vec<Subject>> {
        let context = self.viewer.context();
        let principal = context.principal_id;
        let teams = self
            .entities::<GroupView>()
            .await?
            .into_iter()
            .filter(|team| team.entity().has_member(principal))
            .map(|team| Subject::Group(team.id()));
        // Everyone who may be granted a right is named by an entry for everyone (issues 221, 641).
        let everyone = self.access_policy().grantable(principal).then_some(Subject::Everyone);
        Ok(iter::once(Subject::Actor(principal))
            .chain(everyone)
            .chain(context.roles.iter().copied().map(Subject::Role))
            .chain(teams)
            .collect())
    }

    /// The sessions the viewer deleted and may read as such (issue 164),
    /// in the order the store lists them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn deleted_sessions(&self) -> ViewResult<Vec<DeletedSnapshot<SessionId>>> {
        self.deleted_of(self.stores.sessions.as_ref(), &Query::all(), |session| {
            session.name.to_string()
        })
        .await
        .map_err(|e| ViewError::failed(e, "listing the deleted sessions"))
    }

    /// The deleted of kind `T` that `query` lists for the viewer in `store` (issues 164, 472), each
    /// as an entry called by `name`, with whether they may restore and purge it, in the order the
    /// store lists them: the one place an entry of what was deleted is made, for every kind - those
    /// of an `EntityView` through `deleted`, sessions and their channels by hand.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn deleted_of<T: Stored>(
        &self,
        store: &dyn EntityStore<T>,
        query: &Query<T::Field>,
        name: impl Fn(&T) -> String + Send,
    ) -> StoreResult<Vec<DeletedSnapshot<T::Id>>> {
        let context = self.viewer.context();
        let mut deleted = Vec::new();
        for Deleted { entity, removal } in store.list_deleted(context, query).await?.items {
            let attributes = entity.security_attributes();
            deleted.push(DeletedSnapshot {
                id: entity.id(),
                name: name(&entity),
                // One whose purge is begun is restored by nobody (issue 492).
                can_restore: !entity.record().purging()
                    && self
                        .policies
                        .access_policy()
                        .may::<T>(context, Verb::Restore, attributes)
                        .await,
                deleted: removal,
                can_purge: self
                    .policies
                    .access_policy()
                    .may::<T>(context, Verb::Purge, attributes)
                    .await,
            });
        }
        Ok(deleted)
    }
}

impl Debug for Views {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Views").field("viewer", &self.viewer).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::session::view::testing::*;
    use crate::session::ChannelSpec;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::Participant;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::snapshot::Detail;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_store::testing::record_users;

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn the_views_show_what_their_viewer_may_read_and_do_whether_the_session_runs_or_not() {
        let kernel = owned_kernel(Default::default());
        let register = kernel.session_register();
        let stores = kernel.entity_stores();
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;

        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        session.participants.push(Participant::Agent(helper.id));
        let main = main_channel(&session);
        let running =
            kernel.create_session(as_user(alice.id).context(), session, vec![main]).await.unwrap();
        // Alice's alone: bob takes part in the session, not in this channel.
        let hers = running
            .create_channel(as_user(alice.id).context(), ChannelSpec::new("private"))
            .await
            .unwrap()
            .id();
        let id = running.id();

        let check = |state: &'static str| {
            let kernel = &kernel;
            async move {
                let names = |channels: &[ChannelView]| {
                    channels.iter().map(|c| c.name().to_string()).collect::<Vec<_>>()
                };
                let for_alice = kernel.views(as_user(alice.id)).session(id).await.unwrap();
                assert_eq!(
                    names(&for_alice.channels().await),
                    ["main", "private"],
                    "{state}: the owner reads every channel"
                );
                assert_eq!(
                    for_alice
                        .snapshot(Detail::empty())
                        .await
                        .participants
                        .iter()
                        .filter_map(|p| p.name.as_deref())
                        .collect::<Vec<_>>(),
                    ["alice", "bob", "Helper"],
                    "{state}"
                );
                let for_bob = kernel.views(as_user(bob.id)).session(id).await.unwrap();
                assert_eq!(
                    names(&for_bob.channels().await),
                    ["main"],
                    "{state}: bob is not in the private channel"
                );
                assert!(
                    for_alice.may_change().await && !for_bob.may_change().await,
                    "{state}: the owner changes the session, a participant does not"
                );

                let main = for_alice.channel(for_alice.channels().await[0].id()).await.unwrap();
                assert!(main.may_change().await, "{state}: the owner changes the channel");
                let agent = main
                    .participant(ActorId::Agent(helper.id))
                    .await
                    .expect("the agent is a participant");
                assert_eq!(agent.handle().as_deref(), Some("helper"), "{state}");
                assert!(agent.may_read_context().await, "{state}: alice made the agent");
                assert!(agent.may_cancel().await, "{state}: she may end its answer (issue 243)");
                assert_eq!(
                    agent.state().is_some(),
                    state == "running",
                    "{state}: where it stands, only while it runs"
                );
                let main = &for_bob.channels().await[0];
                assert!(!main.may_change().await, "{state}: a participant does not change it");
                for participant in main.participants().await {
                    assert!(
                        !participant.may_read_context().await,
                        "{state}: bob reads no agent's context"
                    );
                    assert_eq!(
                        participant.may_retry().await,
                        participant.id() == ActorId::Agent(helper.id),
                        "{state}: a participant asks an agent to answer again, nobody else"
                    );
                    assert_eq!(
                        participant.may_cancel().await,
                        participant.id() == ActorId::Agent(helper.id),
                        "{state}: and ends its answer, nobody else's"
                    );
                    assert!(
                        participant.id() == ActorId::Agent(helper.id)
                            || participant.state().is_none(),
                        "{state}: only an agent stands somewhere"
                    );
                }

                let hidden = for_bob.channel(hers).await.expect_err("not bob's to read");
                assert!(
                    matches!(hidden, ViewError::ChannelNotFound { .. }),
                    "{state}: absent, not refused: {hidden}"
                );
                assert_eq!(for_alice.channel(hers).await.unwrap().name(), "private", "{state}");
                let refused = kernel
                    .views(as_user(carol.id))
                    .session(id)
                    .await
                    .expect_err("carol may not see it");
                assert!(
                    matches!(refused, ViewError::NotFound { entity: "session", .. }),
                    "{state}: {refused}"
                );
                assert!(
                    kernel.views(as_user(carol.id)).sessions().await.unwrap().is_empty(),
                    "{state}: nor is it listed for her"
                );
                let listed = kernel.views(as_user(bob.id)).sessions().await.unwrap();
                assert_eq!(listed.len(), 1, "{state}");
                let all = Detail::all();
                assert_eq!(
                    listed[0].snapshot(all).await,
                    for_bob.snapshot(all).await,
                    "{state}: listed as it is reached"
                );
            }
        };
        check("running").await;
        assert!(kernel.stop_session(&SecurityContext::system(), id).await.unwrap(), "it ran");
        check("stopped").await;
        assert!(register.running(id).is_none(), "reaching a session does not start it");
    }

    /// A channel is reached by its coordinates as its session and the session's channel are: not
    /// in a session the viewer cannot read, nor where the session has no such channel.
    #[tokio::test]
    async fn a_channel_is_reached_by_its_session_and_its_id() {
        let kernel = owned_kernel(Default::default());
        let (session_loop, owner, _) = running_session_of_a_user(&kernel).await;
        let session = session_loop.id();
        let main = session_loop.channels()[0].id();
        let views = kernel.views(Viewer::new(owner));
        assert_eq!(views.channel(session, main).await.map(|c| c.id()).ok(), Some(main));
        let none = views.channel(session, ChannelId::new()).await;
        assert!(matches!(none, Err(ViewError::ChannelNotFound { .. })), "no such channel");
        let strangers = kernel.views(as_user(UserId::new()));
        let unread = strangers.channel(session, main).await;
        assert!(
            matches!(unread, Err(ViewError::NotFound { entity: "session", .. })),
            "the session is not theirs"
        );
    }

    #[tokio::test]
    async fn what_was_deleted_is_shown_to_its_owner_with_what_they_may_do_about_it() {
        let kernel = owned_kernel(Default::default());
        let stores = kernel.entity_stores();
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        let channel = main_channel(&session);
        let side = like(&channel, "side");
        let session = stored(&kernel, session, &mut [channel.clone(), side.clone()]).await;
        let alice_ctx = as_user(alice.id).context().clone();
        stores
            .channels
            .delete(&alice_ctx, side.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap();

        let hers = kernel.views(as_user(alice.id));
        let channels = hers.session(session.id).await.unwrap().deleted_channels().await.unwrap();
        assert_eq!(
            channels.iter().map(|c| (c.id, c.name.as_str())).collect::<Vec<_>>(),
            [(side.id, "side")]
        );
        assert!(
            channels[0].can_restore && !channels[0].can_purge,
            "restored by her, purged only with the session"
        );
        assert_eq!(channels[0].deleted.by, ActorId::User(alice.id));
        let his = kernel.views(as_user(bob.id));
        assert!(
            his.session(session.id).await.unwrap().deleted_channels().await.unwrap().is_empty(),
            "not shown to a contributor"
        );

        stores
            .sessions
            .delete(&alice_ctx, session.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap();
        let sessions = hers.deleted_sessions().await.unwrap();
        assert_eq!(sessions.iter().map(|s| s.id).collect::<Vec<_>>(), [session.id]);
        assert!(sessions[0].can_restore && !sessions[0].can_purge, "purging is not the owner's");
        assert!(his.deleted_sessions().await.unwrap().is_empty());

        // Once its purge is begun, nobody restores it (issue 492).
        let system = SecurityContext::system();
        let sessions = &stores.sessions;
        sessions.begin_purge(&system, session.id).await.unwrap().expect("deleted");
        let sessions = hers.deleted_sessions().await.unwrap();
        assert!(!sessions[0].can_restore && !sessions[0].can_purge, "listed, restored by nobody");
    }
}
