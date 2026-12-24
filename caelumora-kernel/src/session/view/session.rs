//! A session as its viewer reached it: its document, and its loop if it
//! runs.

use super::{ChannelView, Views};
use crate::session::channel::ChannelError;
use crate::session::view::AgentView;
use crate::session::view::ProjectView;
use crate::session::{ChannelRun, Found, SessionError, SessionLoop};
use crate::workspace::WorkspaceView;
use anyhow::Error;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::{Channel, ChannelId, Participant};
use caelumora_domain::confidentiality::{Place, Reading};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::project::ProjectId;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::{innermost, Holding, Scope, ScopeField, Scoped};
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::snapshot::{
    CandidateRefusal, CandidateSnapshot, DeletedSnapshot, Detail, ParticipantSnapshot,
    SessionSnapshot,
};
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_domain::user::UserField;
use caelumora_domain::value::language::Language;
use caelumora_domain::value::name::{Name, NameMatch, ScopedName};
use caelumora_domain::value::text::{Briefing, Summary};
use caelumora_domain::value::time_zone::TimeZone;
use caelumora_security::confidentiality::{channel_reading, ReadingBasis};
use caelumora_security::{AccessQuestions, ActionType, SecurityContext, Verb};
use chrono::{DateTime, Utc};
use std::slice;
use std::sync::Arc;
use tracing::warn;

/// A session the viewer may read.
#[derive(Debug, Clone)]
pub struct SessionView {
    views: Views,
    /// The document as it was when the session was reached.
    session: Arc<Session>,
    /// Its loop, if it runs: where its channels are reached through.
    session_loop: Option<Arc<SessionLoop>>,
}

/// The least of a name one searches by (`SessionView::candidates`): fewer
/// characters would list nearly everyone.
const MIN_PREFIX: usize = 2;

/// The most users, and the most agents, a search finds.
const CANDIDATES: usize = 20;

/// Why someone cannot be taken in, as `error` of resolving them or of
/// `Participation::require_admitted` says it; `None` for an error that says nothing about them - a
/// store that failed -, which a search does not show.
fn refusal_of(error: &Error) -> Option<CandidateRefusal> {
    match (error.downcast_ref::<ChannelError>(), error.downcast_ref::<StoreError>()) {
        (Some(ChannelError::NotCleared { .. }), _) => Some(CandidateRefusal::NotCleared),
        (Some(ChannelError::OutOfScope { .. }), _) => Some(CandidateRefusal::OutOfScope),
        (_, Some(StoreError::PermissionDenied(_))) => Some(CandidateRefusal::CannotRun),
        _ => None,
    }
}

/// A channel document of the session, with whether it runs.
type Document = (Arc<Channel>, Option<ChannelRun>);

impl SessionView {
    pub(super) fn of(views: Views, found: Found) -> Self {
        match found {
            Found::Running(session_loop) => {
                let session = session_loop.session();
                Self { views, session, session_loop: Some(session_loop) }
            }
            Found::Stored(session) => {
                Self { views, session: Arc::new(session), session_loop: None }
            }
        }
    }

    pub fn views(&self) -> &Views {
        &self.views
    }

    /// The running session the view was made of, if it runs: for the kernel, where it acts on what
    /// it reads - never handed out of the crate, as a view offers nothing that acts (issue 664); a
    /// plugin's command is handed the running session by its context
    /// (`CommandContext::session_loop`).
    pub(crate) fn session_loop(&self) -> Option<&Arc<SessionLoop>> {
        self.session_loop.as_ref()
    }

    /// The document, as it was when the session was reached.
    pub(crate) fn as_session(&self) -> &Arc<Session> {
        &self.session
    }

    pub fn id(&self) -> SessionId {
        self.session.id
    }

    /// Its name.
    pub fn name(&self) -> &Name {
        &self.session.name
    }

    /// When the session was made.
    pub fn created_at(&self) -> DateTime<Utc> {
        self.session.created_at
    }

    /// The project its results go to (issue 467): its own, or the shared one it lies in.
    pub fn project(&self) -> ProjectId {
        self.session.project
    }

    /// What the session is for, in a line (issue 245); `None` if nobody said.
    pub fn summary(&self) -> Option<&Summary> {
        self.session.summary.as_ref()
    }

    /// What an agent should know before it works in the session (issue 245);
    /// `None` if nobody wrote it.
    pub fn briefing(&self) -> Option<&Briefing> {
        self.session.briefing.as_ref()
    }

    /// The language its channels are held in where they hold none of their
    /// own (issue 425), if any.
    pub fn language(&self) -> Option<&Language> {
        self.session.language.as_ref()
    }

    /// The time zone the session is held in (issue 424), `None` for UTC.
    pub fn time_zone(&self) -> Option<TimeZone> {
        self.session.time_zone
    }

    /// The session as privacy sees it now (issue 134).
    pub fn privacy(&self) -> SessionPrivacy {
        match &self.session_loop {
            Some(session_loop) => session_loop.privacy(),
            None => SessionPrivacy::of(&self.session),
        }
    }

    /// Everyone who takes part in the session - whom a channel can be made
    /// of (issue 09).
    pub fn participants(&self) -> &[Participant] {
        &self.session.participants
    }

    /// Whether the viewer may change the session - rename it, change its
    /// privacy (`UpdateSession`).
    pub async fn may_change(&self) -> bool {
        self.views
            .access_policy()
            .may::<Session>(self.views.context(), Verb::Update, &self.session.security_attributes)
            .await
    }

    /// Whom the viewer could take into the session and, with `channel`, into that channel of it
    /// (issue 221): the users and the agents they may read whose names `name` seeks, each with
    /// whether they take part already and - for whoever may change the session, since it tells
    /// whether someone is cleared for the channel - why they could not be taken in, as
    /// `Participation::require_admitted` decides - whether the session runs or not (issue 659).
    ///
    /// A search by a prefix is for whoever may change the session, since it tells who exists: of
    /// at least `MIN_PREFIX` characters, and at most `CANDIDATES` of each. A whole name (issue
    /// 555) tells nothing the stores do not let the viewer read anyway, and is answered whoever
    /// asks, without a limit: those found nearest from the channel - or the session -, as
    /// `scope::innermost` chooses, a participant of the session lying in it unless in the channel
    /// itself; several if they lie equally near.
    ///
    /// # Errors
    /// `NotPermitted` if the viewer searches by a prefix and may not change the session;
    /// `ChannelNotFound` for a channel they may not read - by a prefix, one long enough to be
    /// searched by; `Failed` if the stores cannot list them.
    pub async fn candidates(
        &self,
        name: &NameMatch,
        channel: Option<ChannelId>,
    ) -> ViewResult<Vec<CandidateSnapshot>> {
        let may_change = self.may_change().await;
        let limit = match name {
            NameMatch::Prefix(prefix) => {
                if !may_change {
                    return Err(ViewError::NotPermitted(
                        ActionType::update(Session::KIND, &self.session.security_attributes)
                            .refused(),
                    ));
                }
                if prefix.trim().chars().count() < MIN_PREFIX {
                    return Ok(Vec::new());
                }
                Some(CANDIDATES)
            }
            NameMatch::Exact(_) => None,
        };
        let channel = match channel {
            Some(id) => Some(self.channel(id).await?),
            None => None,
        };
        let context = self.views.context();
        let stores = self.views.stores();
        let users = stores
            .users
            .list(
                context,
                &Query {
                    limit,
                    ..Query::filtered(Filter::name_matching(UserField::Username, name.clone()))
                },
            )
            .await
            .map_err(|e| ViewError::failed(e, "searching users"))?
            .items;
        let agents = stores
            .agents
            .list(
                context,
                &Query {
                    limit,
                    ..Query::filtered(Filter::name_matching(ScopeField::Name, name.clone()))
                },
            )
            .await
            .map_err(|e| ViewError::failed(e, "searching agents"))?
            .items;
        let found = users
            .iter()
            .map(|user| (Participant::User(user.id), user.scoped_name()))
            .chain(agents.iter().map(|agent| (Participant::Agent(agent.id), agent.scoped_name())));
        let found: Vec<(Participant, ScopedName)> = match name {
            NameMatch::Prefix(_) => found.collect(),
            NameMatch::Exact(_) => self.nearest(found, channel.as_ref()),
        };
        // A channel that cannot run, though its session does, admits nobody: asked nothing of it.
        let admitting = channel.as_ref().filter(|channel| channel.unavailable().is_none());
        let channel_id = admitting.map(ChannelView::id);
        let classified = admitting.map(ChannelView::document);
        let directory = self.views.actor_directory();
        let participation = self.views.participation();
        let mut candidates = Vec::new();
        for (participant, scoped_name) in found {
            let id = participant.actor_id();
            let in_session = self.session.takes_part(id);
            let in_channel = channel.as_ref().is_some_and(|channel| channel.lists(id));
            // Asked as taking them in asks it
            // (`session::procedure::participant::take_into_session`).
            let refusal = match may_change && !in_channel {
                true => async {
                    let session = self.id();
                    let resolving = directory.resolve(&participant, session, channel_id);
                    let resolved = resolving.await?.ok_or(SessionError::CannotTakeIn(id))?;
                    let admitting = slice::from_ref(&resolved);
                    let classified = classified.map(Arc::as_ref);
                    participation.require_admitted(context, classified, admitting).await
                }
                .await
                .err()
                .and_then(|error| refusal_of(&error)),
                false => None,
            };
            let name = scoped_name.name.to_string();
            candidates.push(CandidateSnapshot { id, name, in_session, in_channel, refusal });
        }
        Ok(candidates)
    }

    /// Of `found`, those nearest from `channel` - or from the session without one - for the
    /// viewer, as `scope::innermost` chooses: a participant of the session lies in it, unless it
    /// lies in the channel itself.
    fn nearest(
        &self,
        found: impl IntoIterator<Item = (Participant, ScopedName)>,
        channel: Option<&ChannelView>,
    ) -> Vec<(Participant, ScopedName)> {
        let session = Scope::SessionScope { session_id: self.id() };
        let place = match channel {
            Some(channel) => {
                Scope::ChannelScope { session_id: self.id(), channel_id: channel.id() }
            }
            None => session.clone(),
        };
        let ranked = found.into_iter().map(|(participant, scoped_name)| {
            let lies = match self.session.takes_part(participant.actor_id())
                && scoped_name.scope != place
            {
                true => session.clone(),
                false => scoped_name.scope.clone(),
            };
            (lies, (participant, scoped_name))
        });
        innermost(ranked, &place, self.views.context().principal_id.as_user_id())
    }

    /// The agents of the session the viewer may read (`GetAgent`), by name.
    ///
    /// They are those taking part in it, in any of its channels or in none, and those lying in its
    /// scope or its channels' (`Holding`), as `agent create` makes them. A deleted agent is none.
    ///
    /// # Errors
    /// `Failed` if the store cannot list or read them.
    pub async fn agents(&self) -> ViewResult<Vec<AgentView>> {
        let lying_here = Query::filtered(Agent::lying_in(self.session.as_ref()));
        let mut agents = self.views.entities_where::<AgentView>(&lying_here).await?;
        for participant in &self.session.participants {
            let Some(id) = participant.actor_id().as_agent_id() else { continue };
            if agents.iter().any(|agent| agent.id() == id) {
                continue;
            }
            match self.views.entity::<AgentView>(id).await {
                Ok(agent) => agents.push(agent),
                Err(ViewError::NotFound { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        agents.sort_by(|l, r| l.name().as_str().cmp(r.name().as_str()));
        Ok(agents)
    }

    /// The channels the viewer reaches (`reached`), in the order of the session, each as far as
    /// they read it (`ChannelView::reading`): as a whole, a user those they may read (`GetChannel`)
    /// and are cleared for (issue 133), an agent those its channel may read by their
    /// classifications (issue 17); and those of which something was released to them, entry by
    /// entry (issue 655). A channel whose document or history cannot be read is left out, so that
    /// one broken channel does not hide its session.
    pub async fn channels(&self) -> Vec<ChannelView> {
        self.reached_where(|_| true).await
    }

    /// The channels the viewer reaches, as `channels` lists them, of those that show `participant`
    /// among theirs (`ChannelView::lists`): none read in part, which shows no participants.
    pub async fn channels_listing(&self, participant: ActorId) -> Vec<ChannelView> {
        let mut listing = self.reached_where(|channel| channel.lists(participant)).await;
        listing.retain(|channel| channel.lists(participant));
        listing
    }

    /// The channels the viewer reaches, as `channels` lists them, of those whose document meets
    /// `wanted`.
    ///
    /// `wanted` is asked before the viewer, of documents read in the system's name.
    async fn reached_where(&self, wanted: impl Fn(&Channel) -> bool) -> Vec<ChannelView> {
        let mut reachable = Vec::new();
        for (channel, run) in self.channel_documents().await {
            if wanted(&channel) {
                if let Ok(Some(view)) = self.reached(channel, run).await {
                    reachable.push(view);
                }
            }
        }
        reachable
    }

    /// Channel `id` of the session, if the viewer reaches it (`reached`) - as a whole, or entry by
    /// entry.
    ///
    /// # Errors
    /// `ChannelNotFound` if the session has no such channel, and equally if the viewer does not
    /// reach it, so that channels cannot be probed; `Failed` if what it releases to the viewer
    /// cannot be read.
    pub async fn channel(&self, id: ChannelId) -> ViewResult<ChannelView> {
        let not_found = || ViewError::ChannelNotFound { session: self.id(), channel: id };
        let (channel, run) = self.document(id).await?.ok_or_else(not_found)?;
        self.reached(channel, run).await?.ok_or_else(not_found)
    }

    /// The channel named `name`, as an agent's tools ask for one: if the viewer reaches it
    /// (`reached`) - as a whole, or in part.
    ///
    /// # Errors
    /// `NoChannelNamed` if there is no such channel, and equally if the viewer does not reach it;
    /// `Failed` if what it releases to the viewer cannot be read.
    pub async fn channel_named(&self, name: &str) -> ViewResult<ChannelView> {
        let not_found = || ViewError::NoChannelNamed(name.to_string());
        let (channel, run) = self
            .channel_documents()
            .await
            .into_iter()
            .find(|(c, _)| c.name == name)
            .ok_or_else(not_found)?;
        self.reached(channel, run).await?.ok_or_else(not_found)
    }

    /// `channel`, running as `run` says, as the viewer reaches it (issue 655): read as a whole, or
    /// in part where something of it was released to them (`ChannelView::releases_any`) -
    /// a channel of which nothing was released is not reached at all, so that nothing of it is
    /// told; `None` if the viewer may not read it (`reading`).
    ///
    /// # Errors
    /// `Failed` if what it releases to the viewer cannot be read.
    pub(super) async fn reached(
        &self,
        channel: Arc<Channel>,
        run: Option<ChannelRun>,
    ) -> ViewResult<Option<ChannelView>> {
        let Some(reading) = self.reading(&channel).await else { return Ok(None) };
        let view = ChannelView::of(self.clone(), channel, run, reading);
        Ok(view.releases_any().await?.then_some(view))
    }

    /// How the viewer may read `channel`: as a whole, in part, or
    /// not at all (`None`) - asked as `channel_reading` asks it, an agent
    /// reading from its place, a user by the roles of their context.
    /// Whoever may not read the channel - its owner, its participants, an
    /// agent's owner or the agent itself (issue 264) - reads none of it
    /// (`GetChannel`).
    async fn reading(&self, channel: &Channel) -> Option<Reading> {
        let at = Place::of(channel, self.privacy());
        let basis = ReadingBasis::of(self.views.viewer().place());
        channel_reading(
            self.views.policies(),
            self.views.context(),
            &channel.security_attributes,
            &at,
            basis,
        )
        .await
    }

    /// The document of channel `id`, if the session has it, with its loop if it runs, as the view
    /// reached the session (`document_in`).
    pub(super) async fn document(&self, id: ChannelId) -> ViewResult<Option<Document>> {
        self.document_in(self.session_loop.as_ref(), id).await
    }

    /// The document of channel `id` as it stands now: through the session's loop if it runs now -
    /// not the one the view reached, which a stop or a deletion leaves behind -, else from the
    /// store (`document_in`); none once the session is deleted, which hides its channels with it.
    /// For a channel already reached, whose reading is not asked again.
    ///
    /// # Errors
    /// `Failed` if the store cannot be read.
    pub(super) async fn document_now(&self, id: ChannelId) -> ViewResult<Option<Document>> {
        let running = self.views.running.running(self.id());
        if running.is_none() {
            let session = self
                .views
                .stores()
                .sessions
                .get(&SecurityContext::system(), self.id())
                .await
                .optional()
                .map_err(|e| ViewError::failed(e, format!("reading session {}", self.id())))?;
            if session.is_none() {
                return Ok(None);
            }
        }
        self.document_in(running.as_ref(), id).await
    }

    /// The document of channel `id`, if the session has it, with its loop if `running`. Read in
    /// the system's name: reaching the session was permitted, and whether the channel may be read
    /// is asked of it by who reaches it. A channel the store no longer has is none. Where the
    /// session does not run, read from the store, not of a controller a procedure may hold: every
    /// controller stores each change as it makes it, so the store holds what the controller holds
    /// (issue 659); unlike a state, read of its controller where one lives
    /// (`ChannelStates::read`, `UserChannelStates::read`).
    ///
    /// # Errors
    /// `Failed` if the store cannot be read.
    async fn document_in(
        &self,
        running: Option<&Arc<SessionLoop>>,
        id: ChannelId,
    ) -> ViewResult<Option<Document>> {
        match running {
            Some(session_loop) => {
                Ok(session_loop.listed_channel(id).map(|(channel, run)| (channel, Some(run))))
            }
            None if self.session.channels.contains(&id) => {
                let channel = self
                    .views
                    .stores()
                    .channels
                    .get(&SecurityContext::system(), id)
                    .await
                    .optional()
                    .map_err(|e| ViewError::failed(e, format!("reading channel {id}")))?;
                Ok(channel.map(|channel| (Arc::new(channel), None)))
            }
            None => Ok(None),
        }
    }

    /// The documents of the session's channels `actor` takes or took part in, in the session's
    /// order, read in the system's name: what an agent reaches through itself - its own knowledge
    /// of them, its private notes there (issues 264, 607) -, not through the channels, so that no
    /// `GetChannel` is asked and it keeps them also of a channel it left and its owner may not
    /// read. A channel whose document cannot be read is left out.
    pub async fn channels_taken_part_in(&self, actor: ActorId) -> Vec<Arc<Channel>> {
        let mut found = Vec::new();
        for (channel, _) in self.channel_documents().await {
            let takes_part = channel.participants.iter().any(|p| p.actor_id() == actor);
            if takes_part || channel.former.iter().any(|f| f.participant.actor_id() == actor) {
                found.push(channel);
            }
        }
        found
    }

    /// The session's channel documents, in its order, each with its loop if
    /// it runs. A channel whose document cannot be read is left out.
    async fn channel_documents(&self) -> Vec<Document> {
        match &self.session_loop {
            Some(session_loop) => session_loop
                .listed_channels()
                .into_iter()
                .map(|(channel, run)| (channel, Some(run)))
                .collect(),
            None => {
                let store = &self.views.stores().channels;
                let system = SecurityContext::system();
                let mut channels = Vec::with_capacity(self.session.channels.len());
                for id in &self.session.channels {
                    match store.get(&system, *id).await {
                        Ok(channel) => channels.push((Arc::new(channel), None)),
                        Err(e) => warn!(
                            "Cannot read channel {} of session {}: {}",
                            id, self.session.id, e
                        ),
                    }
                }
                channels
            }
        }
    }

    /// The channels of the session the viewer deleted and may read as such (issue 164). One may be
    /// restored by whoever may restore it and change the session
    /// (`session::procedure::channel::Restore`); none is purged but with the session.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn deleted_channels(&self) -> ViewResult<Vec<DeletedSnapshot<ChannelId>>> {
        let views = self.views();
        let of_this = Query::filtered(Channel::lying_in(&self.session));
        let mut deleted = views
            .deleted_of(views.stores().channels.as_ref(), &of_this, |channel| {
                channel.name.to_string()
            })
            .await
            .map_err(|e| {
                ViewError::failed(
                    e,
                    format!("listing the deleted channels of session {}", self.id()),
                )
            })?;
        // Restoring one changes the session, and none is purged alone.
        let may_change = self.may_change().await;
        for entry in &mut deleted {
            entry.can_restore &= may_change;
            entry.can_purge = false;
        }
        Ok(deleted)
    }

    /// The session as the viewer sees it at this moment (issue 80): with
    /// its participants, and the details `detail` asks for - the channels
    /// the viewer may read, and theirs.
    pub async fn snapshot(&self, detail: Detail) -> SessionSnapshot {
        let mut channels = Vec::new();
        if detail.contains(Detail::CHANNELS) {
            for channel in self.channels().await {
                channels.push(channel.snapshot(detail).await);
            }
        }
        let mut participants = Vec::with_capacity(self.session.participants.len());
        for participant in &self.session.participants {
            let id = participant.actor_id();
            let (name, owner) = self.views.name_and_owner_of(id).await;
            // Theirs to take out by their own act (`LetGo::leaving`, issue 590): themselves,
            // or an agent of theirs that exists, as for a channel (`ParticipantView::may_leave`);
            // the policy is not asked - `LeaveSession` is asked as they leave.
            let can_leave = owner == Some(self.views.context().principal_id);
            participants.push(ParticipantSnapshot { id, name, can_leave });
        }
        // Absent, too, where it is gone or the viewer may not read it.
        let workspace = match self.session.workspace {
            Some(id) => match self.views.entity::<WorkspaceView>(id).await {
                Ok(workspace) => Some(workspace.snapshot().await),
                Err(_) => None,
            },
            None => None,
        };
        // Absent where it is gone or the viewer may not read it, as the workspace.
        let project = match self.views.entity::<ProjectView>(self.project()).await {
            Ok(project) => Some(project.snapshot().await),
            Err(_) => None,
        };
        SessionSnapshot {
            id: self.session.id,
            name: self.session.name.to_string(),
            summary: self.session.summary.clone(),
            briefing: self.session.briefing.clone().filter(|_| detail.contains(Detail::BRIEFING)),
            language: self.session.language.clone(),
            time_zone: self.session.time_zone,
            privacy: self.session.privacy,
            approval_rules: self.session.approval_rules.clone(),
            can_change: self.may_change().await,
            participants,
            channels,
            workspace,
            project,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::session::view::testing::*;
    use crate::session::view::Viewer;
    use crate::testing::World;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::snapshot::Detail;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::value::text::{Briefing, Summary};
    use caelumora_store::testing::record_users;
    use std::collections::HashSet;
    use std::slice;

    /// Issue 590: a session's snapshot says whom the viewer may take out of it by their own act -
    /// themselves and an agent of theirs that exists, nobody else and no agent of another's.
    #[tokio::test]
    async fn a_session_shows_whom_the_viewer_may_take_out_of_it() {
        let world = World::new().await;
        let bobs = world.personality("his", Some(world.bob), &[]).await;
        let alices = world.personality("hers", Some(world.alice), &[]).await;
        let scout = world.agent("scout", world.bob, &bobs).await;
        let aide = world.agent("aide", world.alice, &alices).await;
        let gone = world.agent("gone", world.bob, &bobs).await;
        // In the session alone, so that no actor of theirs runs.
        let session = world.shared_session(&[], &[scout, aide, gone]).await;
        let bob = World::as_user(world.bob);
        let deleted = world.kernel.agent_manager().delete(&bob, gone).await.unwrap();
        assert!(deleted, "deleted, it stays in the session");
        let view = world.kernel.views(Viewer::new(bob)).session(session.id()).await.unwrap();
        let snapshot = view.snapshot(Detail::empty()).await;
        let leaving: HashSet<ActorId> =
            snapshot.participants.iter().filter(|p| p.can_leave).map(|p| p.id).collect();
        assert_eq!(leaving, HashSet::from([ActorId::User(world.bob), ActorId::Agent(scout)]));
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn what_a_place_is_for_is_shown_its_briefing_only_where_asked_for() {
        let kernel = owned_kernel(Default::default());
        let alice = make_user("alice");
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        (session.summary, session.briefing) = (
            Some(Summary::new("Release 2.0").unwrap()),
            Some(Briefing::new("Dates are in UTC.").unwrap()),
        );
        let mut channel = main_channel(&session);
        (channel.summary, channel.briefing) =
            (Some(Summary::new("Planning").unwrap()), Some(Briefing::new("Be brief.").unwrap()));
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        let view = kernel.views(as_user(alice.id)).session(session.id).await.unwrap();
        let listed = view.snapshot(Detail::CHANNELS).await;
        assert_eq!(
            (listed.summary.as_ref().map(Summary::as_str), listed.briefing.as_ref()),
            (Some("Release 2.0"), None),
            "the summary always, the briefing not where listed"
        );
        assert_eq!(
            (
                listed.channels[0].summary.as_ref().map(Summary::as_str),
                listed.channels[0].briefing.as_ref()
            ),
            (Some("Planning"), None)
        );
        let read = view.snapshot(Detail::CHANNELS | Detail::BRIEFING).await;
        assert_eq!(
            (
                read.briefing.as_ref().map(Briefing::as_str),
                read.channels[0].briefing.as_ref().map(Briefing::as_str)
            ),
            (Some("Dates are in UTC."), Some("Be brief."))
        );
    }
}
