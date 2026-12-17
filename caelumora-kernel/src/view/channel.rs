//! A channel as its viewer reached it, and its participants.

use super::participant::{participant_state, AgentParticipant, ParticipantState};
use super::{AgentContextView, EntityView, SessionView, Views, WorkspaceView};
use crate::actor::user::ChannelWatch;
use crate::channel::ChannelLoop;
use crate::moderator::Moderator;
use crate::moderator::ResponderPolicy;
use crate::session::ChannelRun;
use caelumora_api::content::ByteStream;
use caelumora_api::error::AttachmentError;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState};
use caelumora_domain::agent::{Agent, AgentId, PersonalityKind};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{Channel, ChannelId, ChannelState, Participant, ThreadId};
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::confidentiality::{Place, Reading};
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::history::{HistoryField, HistoryPage, Reader, Takes};
use caelumora_domain::inquiry::Inquiry;
use caelumora_domain::message::{Message, MessageId, TokenUsage};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::query::Filter;
use caelumora_domain::removal::Removal;
use caelumora_domain::snapshot::{
    ChannelParticipantSnapshot, ChannelSnapshot, Detail, ThreadSnapshot, Unread,
};
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_domain::tool::ToolSet;
use caelumora_domain::user::UserChannelState;
use caelumora_domain::value::language::Language;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::text::{Briefing, Introduction, Summary};
use caelumora_domain::work::TurnId;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_security::{
    AccessQuestions, ActionType, Enforcement, SecurityContext, Verb, APPROVE, CANCEL,
    READ_COMPONENTS, READ_CONTEXT, RETRY,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tracing::warn;

/// A channel the viewer may read. Of a channel read in part (issue 655) it shows its name,
/// its classification and how it is configured, and of its history what was released to the
/// viewer - nothing of what it holds beyond that: no summary, briefing, participants, threads,
/// workspace or what is new in it, as these are classified as the channel is (`whole`).
#[derive(Debug, Clone)]
pub struct ChannelView {
    session: SessionView,
    /// The document as it was when the channel was reached.
    channel: Arc<Channel>,
    /// Whether it runs; `None` if its session does not.
    run: Option<ChannelRun>,
    /// How far the viewer reads it (`channel_reading`).
    reading: Reading,
}

impl ChannelView {
    pub(super) fn of(
        session: SessionView,
        channel: Arc<Channel>,
        run: Option<ChannelRun>,
        reading: Reading,
    ) -> Self {
        Self { session, channel, run, reading }
    }

    /// The views the channel was reached through - what a plugin's
    /// extension of the channel's view reads with (issue 328).
    pub fn views(&self) -> &Views {
        self.session.views()
    }

    /// How the viewer reads the channel: as a whole, or only what was
    /// released to where they read from (issues 133, 421).
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// Whether the viewer reads the channel as a whole, and so is shown what it holds beyond the
    /// entries of its history released to them.
    pub fn whole(&self) -> bool {
        self.reading == Reading::Whole
    }

    /// The session the channel belongs to.
    pub fn session(&self) -> &SessionView {
        &self.session
    }

    /// The document, as it was when the channel was reached - from its running loop where it runs,
    /// from the store where it does not: what a plugin's writer asks the policy and announces
    /// against, running or not (issue 607).
    pub fn document(&self) -> &Arc<Channel> {
        &self.channel
    }

    /// The workspace of the session, if the viewer may use it in this channel (issue 251, decision
    /// 10): as a current participant, the channel using it, and it and the channel flowing both
    /// ways. Nothing otherwise - also not why, nor that there is one; nothing of a channel read in
    /// part.
    ///
    /// # Errors
    /// `Failed` if reading the workspace failed.
    pub async fn workspace(&self) -> ViewResult<Option<WorkspaceView>> {
        let session = self.session.as_session();
        let Some(id) = session.workspace.filter(|_| self.whole()) else { return Ok(None) };
        let Some(workspace) = self
            .views()
            .controller_manager()
            // Whether the viewer may use it here, `usable_in` decides.
            .workspace_controller(&SecurityContext::system(), id)
            .await
            .optional()
            .map_err(|e| ViewError::failed(e, "reading the session's workspace"))?
        else {
            return Ok(None);
        };
        let usable = workspace
            .usable_in(self.views().context(), session, &self.channel)
            .await
            .map_err(|e| ViewError::failed(e, "reading the session's workspace"))?;
        Ok(match usable {
            Some(workspace) => Some(WorkspaceView::of(self.views().clone(), workspace).await),
            None => None,
        })
    }

    pub fn id(&self) -> ChannelId {
        self.channel.id
    }

    pub fn name(&self) -> &Name {
        &self.channel.name
    }

    /// The kind of the channel's moderator, e.g. `policy_moderator` (issue
    /// 174); `None` if it comes from a component bundle.
    pub fn moderator(&self) -> Option<String> {
        self.views().components().kind_of::<dyn Moderator>(&self.channel.components)
    }

    /// The kind of the policy configured for the moderator's slot, e.g.
    /// `round_robin_policy` (issues 44, 174); `None` if it comes from a
    /// component bundle.
    pub fn responder_policy(&self) -> Option<String> {
        self.views().components().kind_of::<dyn ResponderPolicy>(&self.channel.components)
    }

    /// The classification of the channel's contents (issue 133).
    pub fn classification(&self) -> &Classification {
        &self.channel.classification
    }

    /// The language of its own the channel's conversation is held in (issue
    /// 56), if any.
    pub fn language(&self) -> Option<&Language> {
        self.channel.language.as_ref()
    }

    /// The language the channel's conversation is held in (issue 425): its
    /// own, else its session's as it was when the channel was reached, if
    /// any.
    pub fn effective_language(&self) -> Option<&Language> {
        self.channel.effective_language(self.session.as_session())
    }

    /// What the channel is for, in a line (issue 245); `None` if nobody said, or the viewer reads
    /// the channel in part.
    pub fn summary(&self) -> Option<&Summary> {
        self.channel.summary.as_ref().filter(|_| self.whole())
    }

    /// What an agent should know before it works in the channel (issue 245); `None` if nobody
    /// wrote it, or the viewer reads the channel in part.
    pub fn briefing(&self) -> Option<&Briefing> {
        self.channel.briefing.as_ref().filter(|_| self.whole())
    }

    /// What the channel holds classified `classification`: one side of the
    /// question whether it may be read from elsewhere.
    pub fn place(&self, classification: &Classification) -> Place {
        Place {
            channel: self.channel.id,
            classification: classification.clone(),
            session: self.session.privacy(),
        }
    }

    /// Whether `actor` is among the channel's participants - resting in it included
    /// (`Channel::lists`); never in a channel read in part, whose participants it does not
    /// show.
    pub fn lists(&self, actor: ActorId) -> bool {
        self.whole() && self.channel.lists(actor)
    }

    /// Whether the channel runs: its loop is where an operation goes - `None` also for a viewer who
    /// reads it in part, who acts nowhere in it (issue 655).
    pub fn running(&self) -> Option<&Arc<ChannelLoop>> {
        if !self.whole() {
            return None;
        }
        match &self.run {
            Some(ChannelRun::Running(channel_loop)) => Some(channel_loop),
            Some(ChannelRun::Unavailable(_)) | None => None,
        }
    }

    /// Why the channel does not run though its session does (issues 463, 659), as it may be shown
    /// (`Unavailable::message`): its components or its history cannot be read. `None` if it runs,
    /// or its session does not.
    pub(super) fn unavailable(&self) -> Option<String> {
        match &self.run {
            Some(ChannelRun::Unavailable(cause)) => cause.message(),
            Some(ChannelRun::Running(_)) | None => None,
        }
    }

    /// The channel as the viewer follows it, from now on (`ChannelWatch`, issues 104, 386): what
    /// their own actor in it shows, across its runs, whether the channel runs or not; it is not
    /// started for this. Whether the channel lists them is read as it stands once the watch began
    /// (`SessionView::document_now`), not as this view read it, so that one who left meanwhile is
    /// not followed past the end their actor showed before (issue 567); nothing is asked again.
    /// `None` if the viewer is no user taking part in it, or the channel or its session is gone -
    /// and if they read it in part only, whom it shows none of what goes on in it (issue
    /// 655).
    ///
    /// # Errors
    /// `Failed` if the channel cannot be read.
    pub async fn user_follow(&self) -> ViewResult<Option<ChannelWatch>> {
        let viewer @ ActorId::User(_) = self.views().context().caller_id else { return Ok(None) };
        if !self.whole() {
            return Ok(None);
        }
        let watch =
            ChannelWatch::of(&self.views().outbox_manager().outbox(self.channel.id, viewer));
        let listed = self.session.document_now(self.channel.id).await?;
        Ok(listed.filter(|(channel, _)| channel.lists(viewer)).map(|_| watch))
    }

    /// Whether the viewer may read an entry of the channel classified
    /// `classification`: every one if it reads the channel as a whole, else
    /// those released to where it reads from.
    pub fn may_read_entry(&self, classification: &Classification) -> bool {
        self.reading.admits(classification, self.views().confidentiality().compartments())
    }

    /// Whether the viewer may rename the channel and add or remove its participants
    /// (`UpdateChannel`, issue 46): never in a channel they read in part, where they act
    /// nowhere (issue 655).
    pub async fn may_change(&self) -> bool {
        self.whole()
            && self
                .views()
                .access_policy()
                .may::<Channel>(
                    self.views().context(),
                    Verb::Update,
                    &self.channel.security_attributes,
                )
                .await
    }

    /// Its participants, in the order of the channel - but the deleted agents resting in it (issue
    /// 314), which are former participants (`active_participants`). None of a channel read entry
    /// by entry.
    pub async fn participants(&self) -> Vec<ParticipantView> {
        if !self.whole() {
            return Vec::new();
        }
        let mut participants = Vec::with_capacity(self.channel.participants.len());
        for participant in self.active_participants().await {
            participants.push(ParticipantView::of(self.clone(), participant).await);
        }
        participants
    }

    /// Who takes part in the channel now, in its order - users and agents, but the deleted agents
    /// resting in it (issue 314) -, however far the viewer reads it. Whoever uses it on a channel
    /// read in part names only what was released to the viewer - the author of a released
    /// note, as a released message names its sender -, never who takes part (issue 655).
    pub async fn active_participants(&self) -> Vec<Participant> {
        let mut active = Vec::with_capacity(self.channel.participants.len());
        for participant in &self.channel.participants {
            if self.takes_part(participant).await {
                active.push(participant.clone());
            }
        }
        active
    }

    /// Who took part and left (issue 164), in the order they left, then the deleted agents resting
    /// in the channel (issue 314), removed as their mark says - not even that once they were
    /// purged: their messages are in the history and an agent's state in the store, so what it saw
    /// stays readable. None of a channel read in part.
    pub async fn former_participants(&self) -> Vec<ParticipantView> {
        if !self.whole() {
            return Vec::new();
        }
        let mut former = Vec::with_capacity(self.channel.former.len());
        for left in &self.channel.former {
            former.push(
                ParticipantView::of_former(
                    self.clone(),
                    left.participant.clone(),
                    Some(left.left.clone()),
                )
                .await,
            );
        }
        for participant in &self.channel.participants {
            if !self.takes_part(participant).await {
                former.push(self.resting(participant).await);
            }
        }
        former
    }

    /// The participant `actor` of the channel - or one that took part and left, a former
    /// participant (`ParticipantView::former`, issues 163, 164), a deleted agent resting in it
    /// among them (issue 314). An agent that left before the channel kept who left is known by the
    /// messages it left in the history the viewer sees.
    ///
    /// # Errors
    /// `ParticipantNotFound` if `actor` neither takes part in the channel nor left it, and equally
    /// in a channel read in part; `Failed` if the history cannot be read.
    pub async fn participant(&self, actor: ActorId) -> ViewResult<ParticipantView> {
        let not_found = || ViewError::ParticipantNotFound { channel: self.channel.id, actor };
        if !self.whole() {
            return Err(not_found());
        }
        if let Some(participant) = self.channel.participants.iter().find(|p| p.actor_id() == actor)
        {
            return Ok(match self.takes_part(participant).await {
                true => ParticipantView::of(self.clone(), participant.clone()).await,
                false => self.resting(participant).await,
            });
        }
        if let Some(left) = self.channel.former.iter().find(|f| f.participant.actor_id() == actor) {
            return Ok(ParticipantView::of_former(
                self.clone(),
                left.participant.clone(),
                Some(left.left.clone()),
            )
            .await);
        }
        let ActorId::Agent(agent) = actor else { return Err(not_found()) };
        if self.history_page_of(None, 1, Some(Filter::said_by(actor))).await?.items.is_empty() {
            return Err(not_found());
        }
        Ok(ParticipantView::of_former(self.clone(), Participant::Agent(agent), None).await)
    }

    /// Whether `participant` takes part in the channel now: not an agent
    /// that was deleted, which rests in it until it is restored (issue 314).
    async fn takes_part(&self, participant: &Participant) -> bool {
        match participant {
            Participant::Agent(id) => self.views().agent_of(*id).await.is_some(),
            _ => true,
        }
    }

    /// `participant`, a deleted agent resting in the channel, as a former
    /// participant: removed as its mark says, unknown when once it was purged.
    async fn resting(&self, participant: &Participant) -> ParticipantView {
        let left = match participant {
            Participant::Agent(id) => self.views().agent_removal(*id).await,
            _ => None,
        };
        ParticipantView::of_former(self.clone(), participant.clone(), left).await
    }

    /// The position from which on the viewer sees the history (issues 46,
    /// 417): where the first range of their attendance begins - all of it,
    /// `0`, unless they joined later and were given less, or never took
    /// part. An agent reads as itself, not as the owner it acts for: its
    /// own attendance counts, not the owner's. What a page holds is the
    /// store's to decide by every range; this says where it begins.
    ///
    /// # Errors
    /// `Failed` if the history cannot be read.
    pub async fn visible_from(&self) -> ViewResult<Position> {
        let attended = self
            .views()
            .histories()
            .attendance(self.channel.id, self.reader())
            .await
            .map_err(|e| self.failed_reading(e))?;
        Ok(attended.first().map_or(Position::START, |at| at.range.start))
    }

    /// A page of the channel's line as the viewer sees it (issues 46, 218,
    /// 379, 417, 557): the last `limit` items before the position `before` -
    /// the last ones without it - of those they see in the view of the line
    /// (`Filter::shown_in_line`), as a frontend shows the channel; of a channel read in
    /// part, the messages released to where the viewer reads
    /// from, and nothing of how turns ended. Read from the store, whether the
    /// channel runs or not. A page may be empty either way: a channel read in part is
    /// reached only where something of it was released (issue 655).
    ///
    /// # Errors
    /// `Failed` if the history cannot be read.
    pub async fn history_page(
        &self,
        before: Option<Position>,
        limit: usize,
    ) -> ViewResult<HistoryPage> {
        let line = Filter::shown_in_line(ThreadId::line(self.channel.id), self.reader());
        self.history_page_of(before, limit, Some(line)).await
    }

    /// A page of the items of the history that meet `filter`, of every
    /// thread, as `history_page` gives them: what a search of the history
    /// reads - the last messages containing words, those of one sender, those
    /// of one thread.
    ///
    /// # Errors
    /// As `history_page`.
    pub async fn history_page_of(
        &self,
        before: Option<Position>,
        limit: usize,
        filter: Option<Filter<HistoryField>>,
    ) -> ViewResult<HistoryPage> {
        let filter = self.readable_items(filter);
        self.views()
            .histories()
            .page(
                self.channel.id,
                &self.reading_as().await,
                Position::START,
                before,
                limit,
                filter.as_ref(),
            )
            .await
            .map_err(|e| self.failed_reading(e))
    }

    /// Whether the viewer reads anything of the channel (issue 655): all of it, read as a whole;
    /// read in part, whether one of its entries was released to them - one item looked for.
    ///
    /// # Errors
    /// `Failed` if the history cannot be read.
    pub(super) async fn releases_any(&self) -> ViewResult<bool> {
        if self.whole() {
            return Ok(true);
        }
        Ok(!self.history_page_of(None, 1, None).await?.items.is_empty())
    }

    /// The message `id` as it stands (issue 218), if the viewer sees it in
    /// the history.
    ///
    /// # Errors
    /// `MessageNotFound` if it does not - in a channel read in part also one not released
    /// to them; `Failed` if the history cannot be read.
    pub async fn message(&self, id: MessageId) -> ViewResult<Message> {
        let said = self
            .views()
            .histories()
            .said(self.channel.id, &self.reading_as().await, id)
            .await
            .map_err(|e| self.failed_reading(e))?;
        let seen = said.and_then(|(_, item)| item.event().said().cloned());
        match seen {
            Some(message) if self.may_read_entry(&message.classification) => Ok(message),
            _ => Err(ViewError::MessageNotFound { channel: self.channel.id, message: id }),
        }
    }

    /// The attachment `id` of message `message` as it stands - one it carries, or one its tool
    /// results gave or showed their model (`Message::carried`, issues 282, 512) -, if the viewer
    /// sees the message and may read what it carries. What a result the viewer is not shown gave or
    /// showed is not carried for them. A message the history does not hold yet may be the result
    /// of the viewer's own tool: what the kernel kept for them is found until it does
    /// (`AttachmentManager::kept_content`, issue 547), so that a turn's next step reads it.
    ///
    /// # Errors
    /// As `message`; `Attachment` with `NotFound` if it carries no such attachment or one the
    /// viewer may not read - a channel read in part releases each by its own label.
    pub async fn attachment(&self, message: MessageId, id: ContentId) -> ViewResult<ContentRef> {
        let said = self.message(message).await;
        if self.whole() && matches!(said, Err(ViewError::MessageNotFound { .. })) {
            // Answered only to a reader of the whole channel, for whom no label is in question.
            let attachments = self.views().attachment_manager();
            if let Some(kept) = attachments.kept_content(self.reader(), self.channel.id, id) {
                return Ok(kept);
            }
        }
        let message = said?;
        let attachment = message
            .carried()
            .find(|attachment| {
                attachment.id == id && self.may_read_entry(&attachment.classification)
            })
            .ok_or(AttachmentError::NotFound(id))?;
        Ok(attachment.clone())
    }

    /// The attachment `id` of message `message`, as `attachment` answers it, with its content and
    /// the size its storage gives it - not the reference's, so that what a response says it sends
    /// is what it sends, as `ArtifactView::content` answers.
    ///
    /// # Errors
    /// As `attachment`; `Attachment` with `NotFound` also if the storage has nothing under its
    /// key, `StorageGone`, `Content`.
    pub async fn attachment_content(
        &self,
        message: MessageId,
        id: ContentId,
    ) -> ViewResult<(ContentRef, u64, ByteStream)> {
        let attachment = self.attachment(message, id).await?;
        let (size, content) = self.views().attachment_manager().content_of(&attachment).await?;
        Ok((attachment, size, content))
    }

    /// Whoever reads the history: an agent reads as itself, not as the owner
    /// it acts for - its own limit applies, not the owner's.
    fn reader(&self) -> ActorId {
        self.views().viewer().context().caller_id
    }

    /// How the viewer takes in the channel it reads through the views: a person through a
    /// frontend that shows the whole channel, an agent its threads - who reads, not its actor,
    /// which a channel that does not run has not.
    fn reader_takes(&self) -> Takes {
        match self.reader() {
            ActorId::User(_) => Takes::Channel,
            _ => Takes::Threads,
        }
    }

    /// As whom the viewer reads the history (issue 417): as the participant
    /// they are or were, given what went to them and what they sent - and of
    /// the agents whose context they may read, what only their owner sees
    /// (`contexts_read`, issues 630, 651); as an outsider, given what went
    /// to everybody, if they take no part in the channel or read it from
    /// elsewhere, or in part.
    async fn reading_as(&self) -> Reader {
        let reader = self.reader();
        let took_part = self.lists(reader)
            || self.channel.former.iter().any(|left| left.participant.actor_id() == reader);
        match self.reading {
            Reading::Whole if took_part => {
                let contexts = self.contexts_read().await;
                Reader::Participant { actor: reader, contexts, takes: self.reader_takes() }
            }
            _ => Reader::Outsider,
        }
    }

    /// The agents that take or took part in the channel whose context the viewer may read
    /// (`ReadContextAgent`, issue 630), with the rights as they are now. None for a viewer
    /// that is no user, and none of an agent that is gone, whose context nobody reads.
    async fn contexts_read(&self) -> BTreeSet<AgentId> {
        let mut contexts = BTreeSet::new();
        if !matches!(self.reader(), ActorId::User(_)) {
            return contexts;
        }
        let views = self.views();
        for id in self.channel.agents() {
            let Some(agent) = views.agent_of(id).await else { continue };
            let attributes = &agent.security_attributes;
            if views
                .access_policy()
                .may::<Agent>(views.context(), Verb::Custom(&READ_CONTEXT), attributes)
                .await
            {
                contexts.insert(id);
            }
        }
        contexts
    }

    /// That the history could not be read: `error`, logged.
    fn failed_reading(&self, error: StoreError) -> ViewError {
        warn!("Cannot read the history of channel {}: {}", self.channel.id, error);
        ViewError::failed(error, format!("reading the history of channel {}", self.channel.id))
    }

    /// The items of the history the viewer may read that meet `filter`, as
    /// one condition for the store (issue 421): every item if they read the
    /// channel as a whole; else the messages released, and nothing of how
    /// turns ended - that would tell of work in the channel whose messages
    /// are not released (issue 258).
    fn readable_items(&self, filter: Option<Filter<HistoryField>>) -> Option<Filter<HistoryField>> {
        let compartments = self.views().confidentiality().compartments();
        Filter::all_given([Filter::readable(&self.reading, compartments), filter])
    }

    /// The inquiries the channel's agents wait for (issues 165, 172, 648), read from their turns as
    /// stored - the record they are put again from after a restart - for a viewer who takes part
    /// in the channel as a user: the users answer, and are told of every inquiry as it is put -
    /// sensitive questions only if they are asked. None for any other viewer.
    ///
    /// # Errors
    /// `Failed` if an agent's state cannot be read.
    pub async fn pending_inquiries(&self) -> ViewResult<Vec<Inquiry>> {
        if !self.shows_inquiries() {
            return Ok(Vec::new());
        }
        let mut pending = Vec::new();
        for participant in self.participants().await {
            pending.extend(participant.pending_inquiries().await?);
        }
        Ok(pending)
    }

    /// Whether the viewer is shown the inquiries the channel's agents wait for: as a user who takes
    /// part in it - the users answer - and reads all of it. Who looks, not whose rights they have:
    /// an agent is never shown its owner's (issue 255).
    fn shows_inquiries(&self) -> bool {
        let viewer = self.views().viewer().context().caller_id;
        let takes_part = self
            .channel
            .participants
            .iter()
            .any(|p| matches!(p, Participant::User(_)) && p.actor_id() == viewer);
        takes_part && self.whole()
    }

    /// The session's workspace, if the channel uses it and the viewer may read it as its access
    /// list lets them (issue 23) - and the channel as a whole.
    async fn readable_workspace(&self) -> Option<WorkspaceId> {
        let uses_it = self.channel.uses_workspace && self.whole();
        let id = self.session.as_session().workspace.filter(|_| uses_it)?;
        self.views().entity::<WorkspaceView>(id).await.ok().map(|workspace| workspace.id())
    }

    /// The channel as the viewer sees it at this moment (issue 80), with the details `detail` asks
    /// for - of a channel read in part, what it shows of one (`ChannelView`). A detail that
    /// cannot be read is left empty: the channel can be shown without it.
    pub async fn snapshot(&self, detail: Detail) -> ChannelSnapshot {
        let mut participants = Vec::new();
        let mut former_participants = Vec::new();
        if detail.contains(Detail::PARTICIPANTS) {
            for participant in self.participants().await {
                participants.push(participant.snapshot(detail).await);
            }
            for participant in self.former_participants().await {
                former_participants.push(participant.snapshot(Detail::empty()).await);
            }
        }
        ChannelSnapshot {
            id: self.channel.id,
            name: self.channel.name.to_string(),
            summary: self.summary().cloned(),
            briefing: self.briefing().cloned().filter(|_| detail.contains(Detail::BRIEFING)),
            moderator: self.moderator(),
            responder_policy: self.responder_policy(),
            classification: self.channel.classification.clone(),
            reading: self.reading.clone(),
            language: self.channel.language.clone(),
            effective_language: self.effective_language().cloned(),
            approval_rules: self.channel.approval_rules.clone(),
            uses_workspace: self.channel.uses_workspace,
            workspace_id: self.readable_workspace().await,
            can_change: self.may_change().await,
            unavailable: self.unavailable(),
            participants,
            former_participants,
            unread: match detail.contains(Detail::UNREAD) {
                true => self.unread().await.ok().flatten(),
                false => None,
            },
            threads: match detail.contains(Detail::THREADS) && self.whole() {
                true => self.threads(detail).await,
                false => Vec::new(),
            },
            waiting: detail.contains(Detail::WAITING).then(|| self.waiting()).flatten(),
        }
    }

    /// The threads open in the channel but its line (issue 595), in the order of their ids, as its
    /// state holds them, whether it runs or not (`ControllerManager::read_channel_state`, issue
    /// 659): none if it cannot be read, which is logged. Whoever reads the channel reads them
    /// (issue 557); what is new in each to a viewing user with `Detail::UNREAD` in `detail`.
    async fn threads(&self, detail: Detail) -> Vec<ThreadSnapshot> {
        let opened = |state: &ChannelState| {
            let opened = state.threads.keys().filter_map(|&id| {
                let held = state.held(id)?;
                let recipient = held.delegation.as_ref().map(|delegation| delegation.recipient);
                Some((id, held.opening.clone()?, recipient))
            });
            opened.collect::<Vec<_>>()
        };
        let controllers = self.views().controller_manager();
        let opened = match controllers.read_channel_state(self.channel.id, opened).await {
            Ok(opened) => opened,
            Err(e) => {
                warn!("Cannot read the threads of channel {}: {}", self.channel.id, e);
                Vec::new()
            }
        };
        let mut threads = Vec::new();
        for (id, opening, recipient) in opened {
            let unread = match detail.contains(Detail::UNREAD) {
                true => self.unread_in(id).await.ok().flatten(),
                false => None,
            };
            threads.push(ThreadSnapshot { id, opening, recipient, unread });
        }
        threads
    }

    /// How many inquiries wait in the channel for the viewer (issue 594), if they are a user taking
    /// part in it while it runs: as their actor keeps them (`UserActor::inquiries_to_answer`). Such
    /// a viewer is shown the inquiries pending (`shows_inquiries`): they take part - but for the
    /// moment between their being let go and their actor's end -, and read the whole channel
    /// (issues 603, 655).
    fn waiting(&self) -> Option<usize> {
        let ActorId::User(user) = self.reader() else { return None };
        if !self.whole() {
            return None;
        }
        Some(self.running()?.user_actor(user)?.inquiries_to_answer().len())
    }

    /// What is new in the channel to the viewer (issue 404), if they are a user: what is new in its
    /// line (`unread_in`).
    ///
    /// # Errors
    /// As `unread_in`.
    pub async fn unread(&self) -> ViewResult<Option<Unread>> {
        self.unread_in(ThreadId::line(self.channel.id)).await
    }

    /// What is new in the thread `thread` to the viewer (issues 404, 595), if they are a user
    /// reading the channel as a whole - of one read in part, nothing is new (issue 655): the
    /// messages others said that the viewer hears in the view of that thread (`Filter::shown_in`)
    /// and may read, after the last one they read there and from where their view of the history
    /// begins - counted up to `Unread::CAP` -, and whether one of them addresses them. Read whether
    /// the channel runs or not: what they read of the controller of their state where one lives
    /// (`ControllerManager::read_user_channel_state`), the history from the store.
    ///
    /// # Errors
    /// `Failed` if the history or what the user read cannot be read.
    async fn unread_in(&self, thread: ThreadId) -> ViewResult<Option<Unread>> {
        let viewer @ ActorId::User(user) = self.reader() else { return Ok(None) };
        if !self.whole() {
            return Ok(None);
        }
        let controllers = self.views().controller_manager();
        let read = |state: &UserChannelState| {
            (state.read_in(thread).map(|read| read.message), state.unread_from(thread))
        };
        let reading = controllers.read_user_channel_state(user, self.channel.id, read);
        let (read_up_to, from) = reading.await.map_err(|e| {
            warn!("Cannot read what user {} read of channel {}: {}", user, self.channel.id, e);
            ViewError::failed(e, format!("reading what was read of channel {}", self.channel.id))
        })?;
        let line = ThreadId::line(self.channel.id);
        let heard_from_others = || {
            Filter::all_of([
                Filter::heard(),
                Filter::negated(Filter::said_by(viewer)),
                Filter::shown_in(thread, line, viewer),
            ])
        };
        let new = self.readable_items(Some(heard_from_others()));
        let addressing = self.readable_items(Some(Filter::all_of([
            heard_from_others(),
            Filter::addressing(viewer),
        ])));
        let key = self.channel.id;
        let reader = Reader::participant(viewer, Takes::Channel);
        let counted = self
            .views()
            .histories()
            .page(key, &reader, from, None, Unread::CAP, new.as_ref())
            .await
            .map_err(|e| self.failed_reading(e))?;
        // A message addressing the viewer among those not counted is looked for on its own.
        let addresses_viewer = |item: &ActorEvent| {
            item.said().is_some_and(|message| message.addressees.contains(&viewer))
        };
        let addressed = counted.events().any(addresses_viewer)
            || (counted.items.len() == Unread::CAP
                && !self
                    .views()
                    .histories()
                    .page(key, &reader, from, None, 1, addressing.as_ref())
                    .await
                    .map_err(|e| self.failed_reading(e))?
                    .items
                    .is_empty());
        Ok(Some(Unread { messages: counted.items.len(), addressed, read_up_to }))
    }
}

/// A participant of a channel - a user or an agent - as the
/// viewer reached it. What differs between the kinds is its `ParticipantState`;
/// what the viewer may see of it is decided here, for every kind alike.
#[derive(Debug, Clone)]
pub struct ParticipantView {
    channel: ChannelView,
    participant: Participant,
    /// Took part once and left.
    former: bool,
    /// Who removed it and when, if the channel kept it (issue 164).
    left: Option<Removal>,
    /// What the participant is, as its kind makes it.
    state: Arc<dyn ParticipantState>,
}

impl ParticipantView {
    /// `participant`, who takes part in `channel`.
    async fn of(channel: ChannelView, participant: Participant) -> Self {
        let state = participant_state(channel.views(), &participant, channel.id()).await;
        Self { channel, participant, former: false, left: None, state }
    }

    /// `participant`, who took part in `channel` and left - removed as
    /// `left` says, if the channel kept it.
    async fn of_former(
        channel: ChannelView,
        participant: Participant,
        left: Option<Removal>,
    ) -> Self {
        let state = participant_state(channel.views(), &participant, channel.id()).await;
        Self { channel, participant, former: true, left, state }
    }

    /// Whether the participant took part once and left: not among the channel's
    /// participants any more, but what it said and saw is still there.
    pub fn former(&self) -> bool {
        self.former
    }

    /// Who removed the participant and when (issue 164); `None` for one that
    /// takes part, and for one that left before the channel kept it.
    pub fn left(&self) -> Option<&Removal> {
        self.left.as_ref()
    }

    /// The channel the participant takes part in.
    pub fn channel(&self) -> &ChannelView {
        &self.channel
    }

    /// The views the participant was reached through: in whose name it is read.
    fn views(&self) -> &Views {
        self.channel.views()
    }

    pub fn id(&self) -> ActorId {
        self.participant.actor_id()
    }

    /// `None` for a user or agent that no longer exists.
    pub fn name(&self) -> Option<&Name> {
        self.state.name()
    }

    /// The handle the participant is `@`-mentioned by (`Name::handle`), or `None` if it cannot be
    /// mentioned - participants that no longer exist, names that yield no handle.
    pub fn handle(&self) -> Option<String> {
        self.state.handle()
    }

    /// How the participant is introduced (issue 176): an agent as its
    /// personality introduces it, a user as they introduce themselves in
    /// their profile. `None` for a participant that has no introduction, and
    /// for one that no longer exists. Public, like the
    /// name.
    ///
    /// # Errors
    /// `Failed` if it cannot be read.
    pub async fn introduction(&self) -> ViewResult<Option<Introduction>> {
        self.state.introduction().await
    }

    /// What of the participant is public to everyone in the channel (issue
    /// 403): its name and introduction, as `name` and `introduction` give
    /// them. `None` for a participant that no longer exists.
    ///
    /// # Errors
    /// `Failed` if its introduction cannot be read.
    pub async fn describe(&self) -> ViewResult<Option<ActorDescription>> {
        self.state.describe(self.id()).await
    }

    /// The name of an agent participant's personality, without its scope, and
    /// whether the agent runs here or elsewhere (issue 244). Public, like
    /// its introduction - not the personality itself, which stays its
    /// readers'. `None` for a participant that is no agent and for an agent
    /// whose personality is gone.
    ///
    /// # Errors
    /// `Failed` if it cannot be read.
    pub async fn personality(&self) -> ViewResult<Option<(String, PersonalityKind)>> {
        Ok(self
            .state
            .personality()
            .await?
            .map(|personality| (personality.name.to_string(), personality.kind)))
    }

    /// Who owns an agent participant (issue 244): whose authority it acts with
    /// and who answers for its tool calls. `None` for a participant that is no
    /// agent or no longer exists.
    pub fn owner(&self) -> Option<ActorId> {
        self.state.attributes().map(|attributes| attributes.owner_id)
    }

    /// Whether the viewer may see what this participant saw when it produced a
    /// message (`ReadContextAgent`, issue 41) - only ever for agents.
    pub async fn may_read_context(&self) -> bool {
        match self.state.attributes() {
            Some(attributes) => {
                self.views()
                    .access_policy()
                    .may::<Agent>(self.views().context(), Verb::Custom(&READ_CONTEXT), attributes)
                    .await
            }
            None => false,
        }
    }

    /// Whether the viewer may see which tools the participant has now
    /// (`ReadAgentTools`, issue 194) - only ever for agents.
    pub async fn may_read_tools(&self) -> bool {
        match self.state.attributes() {
            Some(attributes) => {
                self.views()
                    .access_policy()
                    .may_read_agent_tools(
                        self.views().context(),
                        attributes,
                        &self.channel.channel.security_attributes,
                    )
                    .await
            }
            None => false,
        }
    }

    /// Whether the viewer may see which components the participant was built
    /// from (`ReadComponentsAgent`, issue 270) - only ever for agents.
    pub async fn may_read_components(&self) -> bool {
        match self.state.attributes() {
            Some(attributes) => {
                self.views()
                    .access_policy()
                    .may::<Agent>(
                        self.views().context(),
                        Verb::Custom(&READ_COMPONENTS),
                        attributes,
                    )
                    .await
            }
            None => false,
        }
    }

    /// Whether the viewer may approve the tool calls of the participant
    /// (`ApproveAgent`, issue 14) - only ever for agents taking part.
    /// Who may is asked when it calls a tool needing approval; everybody
    /// else sees only that it waits.
    pub async fn may_approve(&self) -> bool {
        match self.state.attributes() {
            Some(attributes) if !self.former => {
                self.views()
                    .access_policy()
                    .may::<Agent>(self.views().context(), Verb::Custom(&APPROVE), attributes)
                    .await
            }
            _ => false,
        }
    }

    /// Whether the viewer may ask the participant to answer again instead of one
    /// of its messages (`RetryChannel`, issues 234, 242) - only ever an
    /// agent taking part that answers again, not one that runs elsewhere.
    /// Whether it does is the agent's to decide. If its kind cannot be
    /// read, it is not offered; nor if its personality is gone: then it is
    /// not run (issue 189).
    pub async fn may_retry(&self) -> bool {
        if self.former {
            return false;
        }
        match self.state.personality().await {
            Ok(Some(personality)) if personality.kind.can_retry() => {
                self.views()
                    .access_policy()
                    .may::<Channel>(
                        self.views().context(),
                        Verb::Custom(&RETRY),
                        &self.channel.channel.security_attributes,
                    )
                    .await
            }
            Ok(_) => false,
            Err(e) => {
                warn!("Reading whether {} can retry failed: {:#}", self.id(), e);
                false
            }
        }
    }

    /// Whether the viewer may end the participant's answer under way
    /// (`CancelChannel`, issues 235, 243) - only ever an agent taking part,
    /// of either kind.
    pub async fn may_cancel(&self) -> bool {
        match self.state.agent() {
            Some(_) if !self.former => {
                self.views()
                    .access_policy()
                    .may::<Channel>(
                        self.views().context(),
                        Verb::Custom(&CANCEL),
                        &self.channel.channel.security_attributes,
                    )
                    .await
            }
            _ => false,
        }
    }

    /// Where the participant stands now (issue 243) - only ever an agent taking
    /// part, read from the running channel; none in a channel that does not
    /// run.
    pub fn state(&self) -> Option<ActorState> {
        self.state.agent()?;
        let actor = self.channel.running().filter(|_| !self.former)?.actor(self.id())?;
        actor.turns().map(|turns| turns.state())
    }

    /// The commands the participant carries out itself that the viewer may see
    /// (issue 269), as the channel lets the viewer see them
    /// (`ChannelLoop::commands_of`, issue 516): none if it carries out none
    /// here - it is no agent, has left - and none while the channel does not
    /// run, when nothing could carry them out.
    pub async fn commands(&self) -> Vec<OperationDescription> {
        if self.former {
            return Vec::new();
        }
        let Some(channel) = self.channel.running() else { return Vec::new() };
        channel.commands_of(self.id(), self.views().context()).await
    }

    /// The tools the participant has now, in their tool sets (issue 194), as it
    /// would offer them at the start of its next turn - read from its
    /// actor, since an agent's tools are built for each of its channels.
    /// None if it has none here: it is no agent run here or has left - and
    /// also while the channel does not run, when its tools are not built.
    ///
    /// # Errors
    /// `Forbidden` if the participant is an agent whose tools the viewer may not
    /// see (`ReadAgentTools`).
    pub async fn tool_sets(&self) -> ViewResult<Vec<ToolSet>> {
        let Some(attributes) = self.state.attributes() else { return Ok(Vec::new()) };
        let views = self.views();
        views
            .access_policy()
            .require(
                views.context(),
                ActionType::ReadAgentTools {
                    agent: attributes,
                    channel: &self.channel.channel.security_attributes,
                },
                |refused| ViewError::Forbidden { actor: self.id(), refused },
            )
            .await?;
        if self.former {
            return Ok(Vec::new());
        }
        let Some(actor) = self.channel.running().and_then(|channel| channel.actor(self.id()))
        else {
            return Ok(Vec::new());
        };
        Ok(actor.tool_sets().await)
    }

    /// The components the participant was built from in this channel, the bundles it includes
    /// resolved (issue 270) - read from its actor, which recorded them when it was built: what it
    /// is, not what its personality would make of it now. None if it is no agent run here or has
    /// left - and also while the channel does not run.
    ///
    /// # Errors
    /// `Forbidden` if the participant is an agent whose components the viewer
    /// may not see (`ReadComponentsAgent`).
    pub async fn components(&self) -> ViewResult<ComponentConfig> {
        let Some(attributes) = self.state.attributes() else {
            return Ok(ComponentConfig::default());
        };
        let views = self.views();
        views
            .access_policy()
            .require(
                views.context(),
                ActionType::custom(Agent::KIND, &READ_COMPONENTS, attributes),
                |refused| ViewError::Forbidden { actor: self.id(), refused },
            )
            .await?;
        if self.former {
            return Ok(ComponentConfig::default());
        }
        let Some(actor) = self.channel.running().and_then(|channel| channel.actor(self.id()))
        else {
            return Ok(ComponentConfig::default());
        };
        Ok(actor.components())
    }

    /// Whether the viewer may delete the participant - an agent that exists,
    /// its owner (`DeleteAgent`, issue 164).
    pub async fn may_delete(&self) -> bool {
        match (self.state.agent(), self.state.attributes()) {
            (Some(_), Some(attributes)) => {
                self.views()
                    .access_policy()
                    .may::<Agent>(self.views().context(), Verb::Delete, attributes)
                    .await
            }
            _ => false,
        }
    }

    /// Whether the viewer may take the participant out of the channel by their own act
    /// (`LetGo::leaving`, issue 562): taking part, and the viewer themselves or an agent of
    /// theirs that exists - whose owner the viewer acts for. Unlike the other questions here, the
    /// policy is not asked: `LeaveChannel` is asked in the participant's own context, an agent's
    /// limited by its personality, which the view does not hold; it is asked as they leave.
    pub fn may_leave(&self) -> bool {
        !self.former && self.owner().unwrap_or(self.id()) == self.views().context().principal_id
    }

    /// What the agent participant's model calls in the channel used (issue 573), as its state
    /// holds it - what its snapshot carries with `Detail::USAGE`, without the questions behind the
    /// snapshot's other fields. `None` for a participant that is no agent, for one whose calls
    /// report no tokens (an external agent), and before its first call.
    ///
    /// # Errors
    /// `Failed` if the agent's state cannot be read.
    pub async fn usage(&self) -> ViewResult<Option<TokenUsage>> {
        let Some(agent) = self.state.agent() else { return Ok(None) };
        Ok(agent.stored().await?.used())
    }

    /// The inquiries the participant's turn waits for (issues 165, 172), as stored and as the
    /// viewer is shown them (`shown`); none for a participant that is no agent or has left.
    ///
    /// # Errors
    /// `Failed` if the agent's state cannot be read.
    async fn pending_inquiries(&self) -> ViewResult<Vec<Inquiry>> {
        match self.state.agent() {
            Some(agent) if !self.former => {
                Ok(self.shown(agent.stored().await?.pending_inquiries()))
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Of `asks`, those the viewer is shown: sensitive questions only to those asked (issue
    /// 165) - in person, never to an agent of theirs.
    fn shown(&self, inquiries: Vec<Inquiry>) -> Vec<Inquiry> {
        let viewer = self.views().viewer().context().caller_id;
        let shown = |inquiry: &Inquiry| inquiry.shown_to().is_none_or(|to| to.contains(&viewer));
        inquiries.into_iter().filter(shown).collect()
    }

    /// What the participant saw in the channel (issue 41): its transcript, the context of each of
    /// its messages, the turns it gave up - of an external agent, what the remote agent was given
    /// (issue 179) - for a viewer who may read its context (`ReadContextAgent`). A participant is
    /// shown only of a channel read as a whole (issue 655).
    ///
    /// # Errors
    /// `NoContext` if the participant is no agent, `Forbidden` if the viewer may not read what it
    /// saw, `Failed` if its state cannot be read.
    pub async fn context(&self) -> ViewResult<AgentContextView> {
        self.readable_agent().await?.context().await
    }

    /// Refuses unless the viewer may read what the agent participant saw (`ReadContextAgent`): for
    /// what a plugin keeps of an agent where only that viewer reads it - its private notes.
    ///
    /// # Errors
    /// `NoContext` if the participant is no agent, `Forbidden` if the viewer may not read what it
    /// saw.
    pub async fn require_read_context(&self) -> ViewResult<()> {
        self.readable_agent().await.map(|_| ())
    }

    /// The participant as an agent whose context the viewer may read.
    async fn readable_agent(&self) -> ViewResult<&AgentParticipant> {
        let no_context = || ViewError::NoContext { actor: self.id() };
        let attributes = self.state.attributes().ok_or_else(no_context)?;
        let views = self.views();
        views
            .access_policy()
            .require(
                views.context(),
                ActionType::custom(Agent::KIND, &READ_CONTEXT, attributes),
                |refused| ViewError::Forbidden { actor: self.id(), refused },
            )
            .await?;
        self.state.agent().ok_or_else(no_context)
    }

    /// The running channel the participant takes part in, if it runs - not for a former one.
    fn running_for_it(&self) -> Option<&Arc<ChannelLoop>> {
        self.channel.running().filter(|_| !self.former)
    }

    /// The threads the participant takes part in (issue 602), as the channel's history records
    /// its memberships, read from the channel's state whether it runs or not
    /// (`ControllerManager::read_channel_state`, issue 659): none for a former one, or if they
    /// cannot be read, which is logged.
    async fn threads(&self) -> Vec<ThreadId> {
        if self.former {
            return Vec::new();
        }
        let (channel, id) = (self.channel.channel.id, self.id());
        let memberships = |state: &ChannelState| state.attendance().memberships(id);
        match self.views().controller_manager().read_channel_state(channel, memberships).await {
            Ok(memberships) => memberships.into_keys().collect(),
            Err(e) => {
                warn!("Cannot read where {} takes part in channel {}: {}", self.id(), channel, e);
                Vec::new()
            }
        }
    }

    /// Its turn under way in each of `threads` (issues 240, 595), from the running channel.
    fn turns_under_way(&self, threads: &[ThreadId]) -> BTreeMap<ThreadId, TurnId> {
        let Some(running) = self.running_for_it() else { return BTreeMap::new() };
        let id = self.id();
        let under_way =
            |thread: &ThreadId| running.turn_under_way(id, *thread).map(|t| (*thread, t));
        threads.iter().filter_map(under_way).collect()
    }

    /// The thread it answers in now (issue 595), from the running channel.
    fn answering_in(&self) -> Option<ThreadId> {
        self.running_for_it()?.answering_in(self.id())
    }

    /// The participant as the viewer sees it at this moment (issue 80), with
    /// the details `detail` asks for - those of an agent taken from its
    /// state, read once for all of them; who it is (`PROFILE`) from its
    /// personality, its owner and a user's profile. What cannot be read is
    /// left out.
    pub async fn snapshot(&self, detail: Detail) -> ChannelParticipantSnapshot {
        let mut wanted = detail & (Detail::USAGE | Detail::INQUIRIES);
        if self.former || !self.channel.shows_inquiries() {
            wanted.remove(Detail::INQUIRIES);
        }
        let state = match self.state.agent() {
            Some(agent) if !wanted.is_empty() => agent
                .stored()
                .await
                .inspect_err(|e| warn!("Reading the state of {} failed: {:#}", self.id(), e))
                .ok(),
            _ => None,
        };
        let mut introduction = None;
        let mut personality = None;
        let (mut owner, mut owner_name) = (None, None);
        if detail.contains(Detail::PROFILE) {
            introduction = self
                .introduction()
                .await
                .inspect_err(|e| warn!("Reading the introduction of {} failed: {:#}", self.id(), e))
                .ok()
                .flatten()
                .map(String::from);
            personality = self
                .personality()
                .await
                .inspect_err(|e| warn!("Reading the personality of {} failed: {:#}", self.id(), e))
                .ok()
                .flatten();
            owner = self.owner();
            if let Some(owner) = owner {
                owner_name = self.views().name_of(owner).await;
            }
        }
        let (personality, personality_kind) = personality.unzip();
        let mut usage = None;
        let mut pending_inquiries = Vec::new();
        if let Some(state) = &state {
            if wanted.contains(Detail::USAGE) {
                usage = state.used();
            }
            if wanted.contains(Detail::INQUIRIES) {
                pending_inquiries = self.shown(state.pending_inquiries());
            }
        }
        // Where it takes part reads the history: shown where asked.
        let threads = match detail.contains(Detail::THREADS) {
            true => self.threads().await,
            false => Vec::new(),
        };
        let turns_under_way = self.turns_under_way(&threads);
        let answering_in = self.answering_in().filter(|_| detail.contains(Detail::THREADS));
        ChannelParticipantSnapshot {
            id: self.id(),
            name: self.name().map(Name::to_string),
            handle: self.handle(),
            can_read_context: self.may_read_context().await,
            can_read_tools: self.may_read_tools().await,
            can_read_components: self.may_read_components().await,
            can_approve: self.may_approve().await,
            can_retry: self.may_retry().await,
            can_cancel: self.may_cancel().await,
            can_delete: self.may_delete().await,
            can_leave: self.may_leave(),
            threads,
            turns_under_way,
            answering_in,
            state: self.state(),
            commands: self.commands().await,
            usage,
            pending_inquiries,
            left: self.left.clone(),
            introduction,
            personality,
            personality_kind,
            owner,
            owner_name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::testing::{Script, ScriptedAgents, TestKernel, World};
    use crate::view::testing::*;
    use crate::view::{AgentContextError, Viewer};
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::testing::{make_personality, waiting_for_approval};
    use caelumora_domain::agent::{AgentChannelState, Personality, PersonalityKind};
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::{ChannelState, Participant, ThreadId};
    use caelumora_domain::course::testing::in_tools;
    use caelumora_domain::history::{Audience, HistoryPage, Recorded};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{CallMeasures, MessageRole};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::snapshot::Detail;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{UserChannelState, UserId};
    use caelumora_domain::value::text::Introduction;
    use caelumora_store::testing::record_users;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::Persistence;
    use std::collections::BTreeSet;
    use std::slice;
    use std::time::Duration;
    use tokio::time;

    /// Issue 594: a channel tells each user taking part in it what waits for them there, as their
    /// actor keeps it - where it is asked for.
    #[tokio::test]
    async fn a_channel_tells_a_user_what_waits_for_them_there() {
        use caelumora_domain::actor::{ActorEvent, Envelope};
        use caelumora_domain::approval::ApproverId;
        use caelumora_domain::inquiry::testing::make_asked_approval;
        use caelumora_domain::inquiry::testing::make_asked_questions;
        let kernel = owned_kernel(Default::default());
        let (session_loop, owner, other) = running_session_of_a_user(&kernel).await;
        let (session, channel) = (session_loop.id(), Arc::clone(&session_loop.channels()[0]));
        let ActorId::User(user) = owner.caller_id else { unreachable!("a user") };
        let actor = channel.user_actor(user).expect("the owner's actor runs");
        let agent = AgentId::new();
        let approver = ActorId::Approver(ApproverId::new());
        let approval = Inquiry::Approval(make_asked_approval(session, channel.id(), agent));
        let questions =
            Inquiry::Questions(make_asked_questions(session, channel.id(), agent, owner.caller_id));
        for (sender, event) in [
            (approver, ActorEvent::InquiryPut { inquiry: approval, to: None }),
            (ActorId::Agent(agent), ActorEvent::InquiryPut { inquiry: questions, to: None }),
        ] {
            let context = EventContext { sender_id: sender, ..channel.event_context() };
            actor.take_in_as_routed(Envelope::new(context, event)).await;
        }

        let waiting = async |viewer: ActorId, detail| {
            let ActorId::User(user) = viewer else { unreachable!("a user") };
            let view = kernel.views(as_user(user)).channel(session, channel.id()).await.unwrap();
            view.snapshot(detail).await.waiting
        };
        assert_eq!(
            waiting(owner.caller_id, Detail::WAITING).await,
            Some(2),
            "an approval, questions"
        );
        assert_eq!(waiting(owner.caller_id, Detail::empty()).await, None, "where asked for");
        assert_eq!(waiting(other, Detail::WAITING).await, Some(0), "their own");
    }

    /// A user follows a channel while it lists them, read as it stands once the watch began - not
    /// as the view read it, nor through the loop it reached: a view read before they left, or
    /// before the session was deleted, gives them no watch, since the end their actor showed came
    /// before it; one read before the session stopped follows it as stored (issue 567).
    #[tokio::test]
    async fn a_user_follows_a_channel_as_it_stands_once_the_watch_began() {
        let kernel = owned_kernel(Default::default());
        let (session_loop, owner, _) = running_session_of_a_user(&kernel).await;
        let session = session_loop.id();
        let views = kernel.views(Viewer::new(owner.clone()));
        let side = spec("side", vec![owner.caller_id]);
        let channel =
            session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let read_before = views.channel(session, channel.id()).await.expect("the owner reads it");
        assert!(read_before.user_follow().await.unwrap().is_some(), "followed while listed");

        channel.leave(&owner, owner.caller_id).await.expect("the owner may leave");
        assert!(read_before.lists(owner.caller_id), "listed as the view read it");
        assert!(read_before.user_follow().await.unwrap().is_none(), "not followed: they left");

        // The session stopped since the view read it: read from the store, as it stands.
        let main = session_loop.channels()[0].id();
        let main_before = views.channel(session, main).await.expect("the owner reads it");
        kernel.stop_session(&owner, session).await.expect("the owner stops it");
        assert!(main_before.user_follow().await.unwrap().is_some(), "still listed, stopped");

        // Deleted since: not the loop the view reached, which still lists them.
        kernel.delete_session(&owner, session).await.expect("the owner deletes it");
        assert!(main_before.user_follow().await.unwrap().is_none(), "not followed: it is gone");
    }

    /// Whether a channel lists the viewer: while they take part in it; not once they left it -
    /// though they may still read it -, nor in a channel that is not there, nor for whom the
    /// session cannot be read.
    #[tokio::test]
    async fn a_channel_lists_the_viewer_while_they_take_part_in_it() {
        let kernel = owned_kernel(Default::default());
        let (session_loop, owner, other) = running_session_of_a_user(&kernel).await;
        let session = session_loop.id();
        let views = kernel.views(Viewer::new(owner.clone()));
        let side = spec("side", vec![owner.caller_id, other]);
        let channel =
            session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let id = channel.id();
        assert!(views.listed_in(session, id).await, "listed");
        assert!(!views.listed_in(session, ChannelId::new()).await, "no such channel");
        let strangers = kernel.views(as_user(UserId::new()));
        assert!(!strangers.listed_in(session, id).await, "the session cannot be read");
        channel.leave(&owner, owner.caller_id).await.expect("the owner may leave");
        assert!(views.channel(session, id).await.is_ok(), "the owner still reads it");
        assert!(!views.listed_in(session, id).await, "left");
    }

    #[tokio::test]
    async fn a_channel_is_described_with_handles_only_for_who_can_be_mentioned() {
        use caelumora_domain::approval::{ApprovalStrategy, Approver};
        use caelumora_domain::channel::InternalActor;

        let kernel = owned_kernel(Default::default());

        let alice = make_user("Alice Example");
        let gone = UserId::new();
        let mut session = make_session("s", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        let mut channel = main_channel(&session);
        channel.participants.push(Participant::User(gone));
        channel.internal_actors.push(InternalActor::Approver(Approver::new(ApprovalStrategy::Any)));
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        let view = kernel
            .views(as_user(alice.id))
            .channel(session.id, channel.id)
            .await
            .unwrap()
            .snapshot(Detail::PARTICIPANTS)
            .await;
        let [alice, gone] = view.participants.as_slice() else {
            panic!(
                "two participants, in order, and the approver none of them (issue 420): {view:?}"
            )
        };
        assert_eq!(
            (alice.name.as_deref(), alice.handle.as_deref()),
            (Some("Alice Example"), Some("alice-example"))
        );
        assert_eq!(
            (gone.name.as_deref(), gone.handle.as_deref()),
            (None, None),
            "a deleted user is listed, but cannot be mentioned"
        );
        assert!(
            view.participants.iter().all(|m| !m.can_read_context),
            "no participant is an agent"
        );
    }

    /// Issue 659: a channel's open threads - to whom each was delegated - and where each
    /// participant takes part are read from its state and its history whether it runs or not: a
    /// session stopped shows them as it did running, and is not started to show them.
    #[tokio::test]
    async fn a_channel_shows_its_threads_and_who_takes_part_where_whether_it_runs_or_not() {
        use crate::channel::testing::given_from;
        use crate::channel::ThreadSpec;
        use caelumora_domain::channel::Circle;
        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let world = World::with(&[], &[&answering], |_| Ok(())).await;
        let alice = World::as_user(world.alice);
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let (id, channel) = (session.id(), main.id());
        let origin = main.at_the_line(world.bob).await;
        let thread = session.open_thread(&alice, channel, ThreadSpec::new(origin)).await.unwrap();
        let founded = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            ..ThreadSpec::new(origin)
        };
        let delegated = session.open_thread(&alice, channel, founded).await.unwrap();
        main.delegate(
            &alice,
            delegated,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .unwrap();
        let shown = || async {
            let views = world.kernel.views(Viewer::new(alice.clone()));
            let view = views.channel(id, channel).await.unwrap();
            let snapshot = view.snapshot(Detail::PARTICIPANTS | Detail::THREADS).await;
            let threads: Vec<(ThreadId, Option<ActorId>)> =
                snapshot.threads.iter().map(|thread| (thread.id, thread.recipient)).collect();
            let his = snapshot.participants.iter().find(|p| p.id == ActorId::User(world.bob));
            let his = his.map(|his| his.threads.iter().copied().collect::<BTreeSet<_>>());
            (threads, his)
        };

        let running = shown().await;
        let mut both = vec![(thread, None), (delegated, Some(helper))];
        both.sort_by_key(|(id, _)| *id);
        assert_eq!(running.0, both, "in the order of their ids, one delegated to the helper");
        let his = BTreeSet::from([ThreadId::line(channel), thread]);
        assert_eq!(running.1, Some(his), "bob drawn in, its author, not into a closed circle");
        drop((session, main));
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        assert_eq!(shown().await, running, "the same once it stopped");
        assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started to read it");
    }

    #[tokio::test]
    async fn a_participants_profile_says_who_it_is_to_everybody_in_the_channel() {
        use caelumora_domain::user::UserProfile;

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let system = SecurityContext::system();
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        // Carol owns the agent but takes no part in the session.
        record_users(stores, &[&carol]).await;
        let introduction = Introduction::new("Answers questions about the weather.").unwrap();
        let personality = Personality {
            kind: PersonalityKind::External,
            introduction: Some(introduction),
            ..make_personality("plain")
        };
        let remote = stored_agent(stores, "Helper", personality, ActorId::User(carol.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(stores, &[&alice, &bob]).await;
        session.participants.push(Participant::Agent(remote.id));
        let mut channel = main_channel(&session);
        stores
            .user_profiles
            .create(
                &system,
                &mut UserProfile::new(
                    alice.id,
                    Some(Introduction::new("I run the project.").unwrap()),
                ),
            )
            .await
            .unwrap();
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        let for_bob = kernel.views(as_user(bob.id)).channel(session.id, channel.id).await.unwrap();
        let plain = for_bob.snapshot(Detail::PARTICIPANTS).await;
        assert!(
            plain
                .participants
                .iter()
                .all(|m| m.introduction.is_none() && m.personality.is_none() && m.owner.is_none()),
            "only with PROFILE: {plain:?}"
        );

        let view = for_bob.snapshot(Detail::PARTICIPANTS | Detail::PROFILE).await;
        let [alice_seen, bob_seen, agent] = view.participants.as_slice() else {
            panic!("three participants, in order: {view:?}")
        };
        assert_eq!(
            alice_seen.introduction.as_deref(),
            Some("I run the project."),
            "as she introduces herself"
        );
        assert_eq!(
            (alice_seen.personality.as_deref(), alice_seen.owner),
            (None, None),
            "a user has neither personality nor owner"
        );
        assert_eq!(bob_seen.introduction, None, "bob did not introduce himself");
        assert_eq!(
            agent.introduction.as_deref(),
            Some("Answers questions about the weather."),
            "as its personality introduces it"
        );
        assert_eq!(
            (agent.personality.as_deref(), agent.personality_kind),
            (Some("plain"), Some(PersonalityKind::External)),
            "public, though bob may not read the personality"
        );
        assert_eq!(
            (agent.owner, agent.owner_name.as_deref()),
            (Some(ActorId::User(carol.id)), Some("carol")),
            "named although carol is not in the session"
        );

        let alone = for_bob
            .participant(ActorId::Agent(remote.id))
            .await
            .unwrap()
            .snapshot(Detail::PROFILE)
            .await;
        assert_eq!(&alone, agent, "a participant asked for alone is shown as in the list");
    }

    /// Issue 404: what is new to a user is what others said that they hear,
    /// after the last message they read and from where their view begins;
    /// the mark moves forward only, and only to a message they see.
    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn what_is_new_to_a_user_is_counted_from_what_they_read() {
        use caelumora_domain::message::{Message, MessageId, MessageRole};
        use caelumora_domain::snapshot::Unread;
        use caelumora_domain::store::StoreError;
        use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
        use caelumora_domain::user::User;

        let kernel = owned_kernel(Default::default());

        let alice = make_user("alice");
        let bob = make_user("bob");
        let carol = make_user("carol");
        let dave = make_user("dave");
        let mut session = make_session("hers", alice.id);
        session.participants =
            record_users(kernel.entity_stores(), &[&alice, &bob, &carol, &dave]).await;
        let mut channel = main_channel(&session);
        channel
            .participants
            .retain(|participant| participant.actor_id() != ActorId::User(carol.id));
        let session =
            persist(&kernel, &SecurityContext::system(), session, slice::from_mut(&mut channel))
                .await;

        let said = |by: &User, text: &str| Message {
            sender_id: ActorId::User(by.id),
            content: Some(text.to_string()),
            ..make_message(MessageId::new())
        };
        let hello = said(&dave, "hello");
        let hers = said(&alice, "hi");
        let step = Message { internal: true, ..said(&bob, "a step") };
        let found = ToolCallResult::of(
            &make_tool_call("search"),
            ToolResultStatus::Ok,
            "found".to_string(),
            Default::default(),
        );
        let work = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![found],
            ..said(&bob, "")
        };
        let asking = Message {
            addressees: vec![ActorId::User(alice.id)],
            ..said(&bob, "@alice, a question")
        };
        // Alice and dave from the start, bob joined after dave's hello (issue 417).
        let context =
            EventContext::new(channel.session_id, channel.id, ActorId::None, String::new());
        let by_alice = EventContext {
            sender_id: ActorId::User(alice.id),
            sender_name: "alice".to_string(),
            ..context.clone()
        };
        let joined = |who: &User| {
            Recorded::new(
                ActorEvent::ParticipantJoined {
                    participant: ActorId::User(who.id),
                    name: who.username.to_string(),
                    into_channel: false,
                },
                ActorId::User(alice.id),
                Audience::Everybody,
                &by_alice,
            )
        };
        let mut state = ChannelState::new(channel.id);
        state.enter(joined(&alice));
        state.enter(joined(&dave));
        state.push(&context, hello.clone());
        state.enter(joined(&bob));
        for message in [&hers, &step, &work, &asking] {
            state.push(&context, message.clone());
        }
        // Said in another thread (issue 557): left out of the line's view but where it addresses
        // the viewer, and counted there alone.
        let aside =
            Message { addressees: vec![ActorId::User(bob.id)], ..said(&dave, "@bob, aside") };
        let elsewhere = EventContext { thread_id: ThreadId::new(), ..context };
        state.push(&elsewhere, aside.clone());
        kernel.state_store().put(channel.id, &mut state).await.unwrap();

        let unread_of = |viewer: &User| {
            let (kernel, viewer) = (&kernel, viewer.id);
            async move {
                let channel =
                    kernel.views(as_user(viewer)).channel(session.id, channel.id).await.unwrap();
                channel.snapshot(Detail::UNREAD).await.unread
            }
        };
        let unread =
            |messages, addressed, read_up_to| Some(Unread { messages, addressed, read_up_to });
        assert_eq!(
            unread_of(&alice).await,
            unread(2, true, None),
            "the others' words in the line, not her own, bob's steps, the results of his work or \
             what was said in another thread"
        );
        assert_eq!(
            unread_of(&bob).await,
            unread(2, true, None),
            "hers, from where his view begins, and what addresses him in another thread"
        );
        let without = kernel
            .views(as_user(alice.id))
            .channel(session.id, channel.id)
            .await
            .unwrap()
            .snapshot(Detail::empty())
            .await;
        assert_eq!(without.unread, None, "only where it is asked for");
        let line = kernel.views(as_user(alice.id)).channel(session.id, channel.id).await.unwrap();
        let page = line.history_page(None, 20).await.unwrap();
        let read: Vec<_> = page.events().filter_map(ActorEvent::said).map(|m| m.id).collect();
        assert!(read.contains(&asking.id) && !read.contains(&aside.id), "a page of the line");
        let his = kernel.views(as_user(bob.id)).channel(session.id, channel.id).await.unwrap();
        let page = his.history_page(None, 20).await.unwrap();
        let read: Vec<_> = page.events().filter_map(ActorEvent::said).map(|m| m.id).collect();
        assert!(read.contains(&aside.id), "with what addresses him in another thread");

        let controller = |user: &User| {
            let (kernel, user) = (&kernel, user.id);
            async move {
                Arc::clone(kernel.views(as_user(user)).controller_manager())
                    .user_channel_state_controller(as_user(user).context(), user, channel.id)
                    .await
                    .unwrap()
            }
        };
        let line = ThreadId::line(channel.id);
        let mark = |user: &User, message: MessageId| {
            let (controller, user) = (controller(user), user.id);
            async move {
                controller.await.mark_read(as_user(user).context(), session.id, line, message).await
            }
        };
        mark(&alice, hello.id).await.expect("hers to mark");
        assert_eq!(unread_of(&alice).await, unread(1, true, Some(hello.id)), "after what she read");
        mark(&alice, asking.id).await.expect("hers to mark");
        assert_eq!(unread_of(&alice).await, unread(0, false, Some(asking.id)));
        mark(&alice, hello.id).await.expect("an older one is no error");
        assert_eq!(
            unread_of(&alice).await,
            unread(0, false, Some(asking.id)),
            "but does not move the mark back"
        );
        assert_eq!(
            kernel
                .state_store()
                .get::<UserChannelState>((bob.id, channel.id))
                .await
                .unwrap()
                .and_then(|state| state.read_in(line)),
            None,
            "hers alone"
        );

        let not_found = |result: Result<(), StoreError>, entity: &str| {
            matches!(
                result,
                Err(StoreError::NotFound { entity: found, .. }) if found == entity
            )
        };
        assert!(
            not_found(mark(&bob, hello.id).await, "message"),
            "not before where his view begins"
        );
        assert!(
            not_found(mark(&bob, MessageId::new()).await, "message"),
            "nor what was never said"
        );
        assert!(
            not_found(mark(&carol, hello.id).await, "channel"),
            "nor in a channel she does not read"
        );
        let elsewhere = controller(&alice)
            .await
            .mark_read(as_user(alice.id).context(), SessionId::new(), line, hers.id)
            .await;
        assert!(not_found(elsewhere, "channel"), "nor in another session");
        let forged = controller(&alice)
            .await
            .mark_read(as_user(bob.id).context(), session.id, line, hers.id)
            .await;
        assert!(
            matches!(forged, Err(StoreError::Validation(_))),
            "nor by someone else: {forged:?}"
        );
        assert_eq!(
            unread_of(&alice).await,
            unread(0, false, Some(asking.id)),
            "none of it changed anything"
        );
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn what_a_channel_holds_is_read_through_its_nodes_and_a_participants_context_by_who_may()
    {
        use caelumora_domain::message::{Message, MessageId};

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        session.participants.push(Participant::Agent(helper.id));
        let mut channel = main_channel(&session);
        let session =
            persist(&kernel, &SecurityContext::system(), session, slice::from_mut(&mut channel))
                .await;

        // What was said, of which bob - who joined later - sees the end only.
        let said =
            |t: &str| Message { content: Some(t.to_string()), ..make_message(MessageId::new()) };
        let (first, second) = (said("first"), said("second"));
        // And so does the agent, though alice, for whom it acts, sees it all
        // (issue 417).
        let alice_id = ActorId::User(alice.id);
        let context =
            EventContext::new(channel.session_id, channel.id, ActorId::None, String::new());
        let by_alice = EventContext {
            sender_id: alice_id,
            sender_name: "alice".to_string(),
            ..context.clone()
        };
        let joined = |who: ActorId| {
            Recorded::new(
                ActorEvent::ParticipantJoined {
                    participant: who,
                    name: who.to_string(),
                    into_channel: false,
                },
                alice_id,
                Audience::Everybody,
                &by_alice,
            )
        };
        let mut state = ChannelState::new(channel.id);
        state.enter(joined(alice_id));
        state.push(&context, first.clone());
        state.enter(joined(ActorId::User(bob.id)));
        state.enter(joined(ActorId::Agent(helper.id)));
        state.push(&context, second.clone());
        kernel.state_store().put(channel.id, &mut state).await.unwrap();
        // What the agent saw.
        let mut agent_state = AgentChannelState::default();
        agent_state.record.transcript.push(ThreadId::default(), first.clone());
        kernel.state_store().put((helper.id, channel.id), &mut agent_state).await.unwrap();

        let reach = |viewer: Viewer| {
            let kernel = &kernel;
            async move { kernel.views(viewer).channel(session.id, channel.id).await.unwrap() }
        };
        let for_alice = reach(as_user(alice.id)).await;
        let texts = |messages: &[Message]| {
            messages.iter().filter_map(|m| m.content.clone()).collect::<Vec<_>>()
        };
        assert_eq!(texts(&messages(&whole(&for_alice).await.unwrap())), ["first", "second"]);
        assert_eq!(
            texts(&messages(&whole(&reach(as_user(bob.id)).await).await.unwrap())),
            ["second"],
            "bob joined after the first"
        );
        let as_helper = Viewer::new(
            SecurityContext::new(ActorId::User(alice.id), session.id, channel.id).next(
                ActorId::Agent(helper.id),
                ActorId::User(alice.id),
                ActorId::User(alice.id),
            ),
        );
        assert_eq!(
            texts(&messages(&whole(&reach(as_helper).await).await.unwrap())),
            ["second"],
            "the agent reads with its own limit, not its owner's"
        );
        // In pages (issue 218), with the same limits.
        let page_texts = |page: &HistoryPage| {
            page.events()
                .filter_map(ActorEvent::said)
                .filter_map(|m| m.content.clone())
                .collect::<Vec<_>>()
        };
        let last = for_alice.history_page(None, 1).await.unwrap();
        assert_eq!(page_texts(&last), ["second"]);
        // Before it the joins of bob and the agent, the first, and her own join.
        let before = for_alice.history_page(last.earlier, 4).await.unwrap();
        assert_eq!(
            (page_texts(&before), before.earlier),
            (vec!["first".to_string()], None),
            "the page before it, and nothing older"
        );
        let for_bob = reach(as_user(bob.id)).await;
        let his = for_bob.history_page(None, 10).await.unwrap();
        assert_eq!(
            (page_texts(&his), his.earlier),
            (vec!["second".to_string()], None),
            "bob's from where he joined"
        );
        assert_eq!(for_alice.message(first.id).await.unwrap().content.as_deref(), Some("first"));
        assert!(
            matches!(for_bob.message(first.id).await, Err(ViewError::MessageNotFound { .. })),
            "not before where his view begins"
        );
        assert_eq!(for_bob.message(second.id).await.unwrap().id, second.id);

        let agent = for_alice.participant(ActorId::Agent(helper.id)).await.unwrap();
        let seen = agent.context().await.expect("alice made the agent");
        assert_eq!(seen.transcript().messages(ThreadId::default()).len(), 1);
        assert!(
            matches!(seen.context_of(first.id).await, Err(AgentContextError::NotRecorded { .. })),
            "the agent did not produce it"
        );
        let refused = reach(as_user(bob.id))
            .await
            .participant(ActorId::Agent(helper.id))
            .await
            .unwrap()
            .context()
            .await
            .expect_err("not bob's to read");
        assert!(matches!(refused, ViewError::Forbidden { .. }), "{refused}");
        let none = for_alice
            .participant(ActorId::User(bob.id))
            .await
            .unwrap()
            .context()
            .await
            .expect_err("a user saw nothing");
        assert!(matches!(none, ViewError::NoContext { .. }), "{none}");
        assert!(matches!(
            for_alice.participant(ActorId::System).await,
            Err(ViewError::ParticipantNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn the_approvals_a_channel_waits_for_are_read_from_its_agents_turns() {
        use caelumora_domain::tool::ToolCallState;

        let kernel = owned_kernel(Default::default());

        let register = kernel.session_register();
        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let mut channel = main_channel(&session);
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        // The agent's turn waits for one call, the other was approved.
        let calls = vec![make_tool_call("delete")];
        let mut state = waiting_for_approval(session.id, channel.id, helper.id, calls);
        let turn = state
            .threads
            .entry(ThreadId::line(channel.id))
            .or_default()
            .turn
            .as_mut()
            .expect("a turn");
        let asking =
            turn.tool_step().map(|step| step.calls()[0].clone()).expect("in its tool step");
        let waiting = asking.approval_id();
        turn.course = in_tools(vec![asking, ToolCallState::approved(make_tool_call("echo"))]);
        kernel.state_store().put((helper.id, channel.id), &mut state).await.unwrap();

        let main = kernel.views(as_user(alice.id)).channel(session.id, channel.id).await.unwrap();
        let pending = main.pending_inquiries().await.unwrap();
        let [Inquiry::Approval(asked)] = pending.as_slice() else {
            panic!("only the call that waits, for an approval: {pending:?}")
        };
        assert_eq!(
            (asked.id, asked.agent_id, asked.channel_id, asked.tool_call.description.as_deref()),
            (waiting.expect("the call waits"), helper.id, channel.id, Some("call delete"))
        );
        assert!(register.running(session.id).is_none(), "read without starting the session");
    }

    #[tokio::test]
    async fn a_participant_s_answer_under_way_is_in_the_snapshot_of_its_channel() {
        use caelumora_domain::actor::{ActorEvent, ActorId};
        use std::collections::BTreeMap;

        let store = Persistence::in_memory();
        let kernel = TestKernel {
            store: store.clone(),
            libraries: vec![&ScriptedAgents(Script::Hangs)],
            ..Default::default()
        }
        .build();
        let system = SecurityContext::system();

        let alice = make_user("alice");
        let participants = record_users(kernel.entity_stores(), &[&alice]).await;
        let thinker = stored_agent(
            kernel.entity_stores(),
            "thinker",
            make_personality("thinker"),
            ActorId::User(alice.id),
        )
        .await;
        let agent = ActorId::Agent(thinker.id);

        let alice_ctx =
            SecurityContext::new(ActorId::User(alice.id), Default::default(), Default::default());
        let mut session = make_session("thinking", UserId::new());
        session.participants = participants;
        session.participants.push(Participant::Agent(thinker.id));
        let session = create(&kernel, &alice_ctx, session).await.unwrap();
        let channel = session
            .create_channel(&alice_ctx, spec("talk", vec![ActorId::User(alice.id), agent]))
            .await
            .unwrap();
        let alice_actor = channel.user_actor(alice.id).unwrap();
        // Following from the moment it is called, as the user would.
        let shown = |wanted: &'static str| {
            let mut events = alice_actor.watch();
            async move {
                time::timeout(Duration::from_secs(5), async {
                    loop {
                        let envelope = events.recv().await.expect("the channel is running");
                        if envelope.context.sender_id == agent && envelope.event.kind() == wanted {
                            break envelope.event;
                        }
                    }
                })
                .await
                .unwrap_or_else(|_| panic!("the agent sends {wanted}"))
            }
        };
        let participant = || async {
            let view = kernel
                .views(Viewer::new(alice_ctx.clone()))
                .channel(session.id(), channel.id())
                .await
                .unwrap();
            view.snapshot(Detail::PARTICIPANTS | Detail::THREADS)
                .await
                .participants
                .into_iter()
                .find(|m| m.id == agent)
                .expect("a participant")
        };
        let line = ThreadId::line(channel.id());
        let under_way = || async {
            let participant = participant().await;
            (participant.turns_under_way, participant.answering_in)
        };
        assert_eq!(participant().await.threads, [line], "it takes part in the line");
        assert_eq!(under_way().await, (BTreeMap::new(), None), "nothing under way yet");

        let started = shown("ResponseStarted");
        channel
            .user_actor(alice.id)
            .unwrap()
            .send_message(None, Some("hello".to_string()), None, Vec::new())
            .await
            .unwrap();
        let ActorEvent::ResponseStarted { turn_id } = started.await else { unreachable!() };
        assert_eq!(
            under_way().await,
            (BTreeMap::from([(line, turn_id)]), Some(line)),
            "the turn its start announced, where it answers"
        );

        let ended = shown("TurnFinished");
        channel.cancel_actor(&alice_ctx, agent).await.unwrap();
        ended.await;
        assert_eq!(under_way().await, (BTreeMap::new(), None), "over once it ended");
        kernel.stop_session(&system, session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn who_left_is_a_former_participant_with_who_removed_them_also_without_a_word() {
        use caelumora_domain::channel::FormerParticipant;
        use caelumora_domain::removal::Removal;

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        session.participants.push(Participant::Agent(helper.id));
        // Both took part and were removed by alice, neither said anything.
        let mut channel = main_channel(&session);
        channel.participants.retain(|p| {
            p.actor_id() != ActorId::User(bob.id) && p.actor_id() != ActorId::Agent(helper.id)
        });
        let removed = Removal::now(ActorId::User(alice.id));
        channel.former = vec![
            FormerParticipant { participant: Participant::User(bob.id), left: removed.clone() },
            FormerParticipant { participant: Participant::Agent(helper.id), left: removed.clone() },
        ];
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        let reached = kernel
            .views(as_user(alice.id))
            .channel_of(session.id, channel.id)
            .await
            .unwrap()
            .there()
            .expect("there");
        let former =
            reached.participant(ActorId::Agent(helper.id)).await.expect("kept as having left");
        assert!(former.former() && former.left() == Some(&removed));
        assert!(former.context().await.is_ok(), "what it saw is still the owner's to read");
        let bob_left = reached.participant(ActorId::User(bob.id)).await.expect("a user too");
        assert!(bob_left.former() && bob_left.name().map(Name::as_str) == Some("bob"));
        assert_eq!(
            reached.former_participants().await.iter().map(ParticipantView::id).collect::<Vec<_>>(),
            [ActorId::User(bob.id), ActorId::Agent(helper.id)],
            "in the order they left"
        );
        assert!(
            reached.participants().await.iter().all(|m| !m.former()),
            "not among the participants"
        );

        let snapshot = reached.snapshot(Detail::PARTICIPANTS).await;
        assert_eq!(snapshot.former_participants.len(), 2);
        assert!(
            snapshot.former_participants.iter().all(|m| m.left.as_ref() == Some(&removed)),
            "each with who removed it, and when"
        );
        assert!(snapshot.participants.iter().all(|m| m.left.is_none()));
    }

    #[tokio::test]
    async fn a_snapshot_holds_the_details_asked_for_and_no_others() {
        use caelumora_domain::message::{Message, TokenUsage};
        use caelumora_domain::snapshot::ChannelParticipantSnapshot;

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let mut channel = main_channel(&session);
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;
        // What the agent's call used, and a call its turn waits to have
        // approved.
        let measures = CallMeasures {
            prompt_tokens: Some(1000),
            completion_tokens: Some(50),
            context_size: Some(8192),
            ..CallMeasures::default()
        };
        let answer = Message {
            sender_id: ActorId::Agent(helper.id),
            measures: Some(measures),
            content: None,
            role: MessageRole::Assistant,
            ..make_message(MessageId::new())
        };
        let calls = vec![make_tool_call("delete")];
        let mut state = waiting_for_approval(session.id, channel.id, helper.id, calls);
        state.threads.entry(ThreadId::line(channel.id)).or_default().used =
            TokenUsage::counted(None, &measures);
        state.record.transcript.push(ThreadId::default(), answer);
        kernel.state_store().put((helper.id, channel.id), &mut state).await.unwrap();

        let views = kernel.views(as_user(alice.id));
        let main = views.channel(session.id, channel.id).await.unwrap();
        // As counted: the last call's measure, read as it is stored (issue 390).
        let expected = TokenUsage {
            calls: 1,
            prompt_tokens: 1000,
            completion_tokens: 50,
            context_size: Some(8192),
            context_tokens: 1050,
        };
        let details = |participant: &ChannelParticipantSnapshot| {
            (participant.usage, participant.pending_inquiries.len())
        };

        let all = main.snapshot(Detail::PARTICIPANTS | Detail::USAGE | Detail::INQUIRIES).await;
        let [user, agent] = all.participants.as_slice() else {
            panic!("two participants: {all:?}")
        };
        assert_eq!(details(user), (None, 0), "a user has none of them");
        assert_eq!(details(agent), (Some(expected), 1), "an agent's, from its state");
        let alone = main
            .participant(ActorId::Agent(helper.id))
            .await
            .unwrap()
            .snapshot(Detail::USAGE)
            .await;
        assert_eq!(details(&alone), (Some(expected), 0), "only what was asked for");
        let usage = |actor| {
            let main = main.clone();
            async move { main.participant(actor).await.unwrap().usage().await }
        };
        assert_eq!(usage(ActorId::Agent(helper.id)).await.unwrap(), Some(expected), "as carried");
        assert_eq!(usage(ActorId::User(alice.id)).await.unwrap(), None, "a user's is none");
        let plain = main.snapshot(Detail::PARTICIPANTS).await;
        assert!(plain.participants.iter().all(|m| details(m) == (None, 0)), "none asked for");
        assert!(
            main.snapshot(Detail::USAGE).await.participants.is_empty(),
            "no participants to carry it"
        );
        let listed = views.session(session.id).await.unwrap().snapshot(Detail::CHANNELS).await;
        assert!(
            !listed.channels.is_empty()
                && listed.channels.iter().all(|c| c.participants.is_empty()),
            "only what was asked for"
        );
    }
}
