//! How agents' notes are reached: by an agent's work, through its reader and its writer, and by
//! whoever reads a channel or an agent, through the extensions of the kernel's views.
//!
//! The reader (`WorkNotesReader`) and the writer (`WorkNotesWriter`) of a work are made by the
//! plugin from the session of every piece of work as the work reads it. The extensions are the
//! channel's board (`AgentNotesBoard`) and an agent's private notes (`SessionAgentNotes`).
//!
//! The board of a channel holds the notes of the agents taking part in it
//! ([581](../../../issues/581-the-notes-of-an-agent-that-left-fall-off-the-board.md)), read as the
//! channel's: whoever reads the channel reads them, of a channel read in part those released to
//! where they read from. An agent's private notes are read by itself (of the session's other
//! channels as far as each may be copied into where it reads from, reached through itself rather
//! than through the channels) and by whoever may read what it saw (`ReadContextAgent`), through the
//! channels they read. The documents are read in the system's name once the view decided; a change
//! is committed in the name of the work, checked: of the ledgers of the work's agent in the work's
//! channel alone, a new note of a number reserved and never given, a note changed one that stands,
//! each classified within the work, a reclassification as the policy lets the author.

use crate::controller::NotesController;
use crate::manager::NotesManager;
use anyhow::anyhow;
use async_trait::async_trait;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_api::staging::{CommitError, CommitResult, Committing};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::{Classification, Place};
use caelumora_domain::digest::Digest;
use caelumora_domain::ledger::Change;
use caelumora_domain::message::MessageId;
use caelumora_domain::store::StoreResult;
use caelumora_kernel::session::view::{ChannelView, SessionView, Views};
use caelumora_notes_domain::extension::{NotesReader, NotesWriter};
use caelumora_notes_domain::note::{
    AgentNotes, Note, NoteChange, NoteId, NoteKind, NoteLedger, PrivateNotesElsewhere,
    PublishedNotes,
};
use caelumora_security::{ActionType, Enforcement, Verb, RECLASSIFY};
use std::collections::HashSet;
use std::sync::Arc;
use tracing::warn;

/// The notes the plugin keeps, as the views reach them.
fn manager(views: &Views) -> ViewResult<&Arc<NotesManager>> {
    views.service::<NotesManager>().ok_or_else(|| {
        ViewError::Failed(anyhow!("no notes are kept: the kernel was built without their plugin"))
    })
}

/// What a channel's view lists of the notes its agents published: their board.
#[async_trait]
pub trait AgentNotesBoard {
    /// The notes the agents published, in the channel's order: of a channel read as a whole, one
    /// entry for every agent taking part; of a channel read in part, which shows no
    /// participants (issue 655), one for every agent taking part that published notes released to
    /// where the viewer reads from (`ChannelView::active_participants`) - those notes alone, named
    /// as their author, as a released message shows its sender (`Views::name_of`) - none, if none
    /// was released.
    ///
    /// # Errors
    /// `Failed` if what an agent noted cannot be read.
    async fn notes(&self) -> ViewResult<Vec<PublishedNotes>>;
}

#[async_trait]
impl AgentNotesBoard for ChannelView {
    async fn notes(&self) -> ViewResult<Vec<PublishedNotes>> {
        let manager = manager(self.views())?;
        let whole = self.whole();
        let taking_part = self.active_participants().await;
        let mut published = Vec::new();
        for agent in taking_part.iter().filter_map(|p| p.actor_id().as_agent_id()) {
            let stored = manager.stored(agent, self.id()).await.map_err(|e| {
                ViewError::failed(e, format!("reading the notes of {agent} in {}", self.id()))
            })?;
            let notes = released(self, stored.public.current());
            if !whole && notes.is_empty() {
                continue;
            }
            let actor = ActorId::Agent(agent);
            published.push(PublishedNotes {
                agent: actor,
                name: self.views().name_of(actor).await.unwrap_or_default(),
                notes,
                digest: stored.public.digest(),
            });
        }
        Ok(published)
    }
}

/// An agent's private notes in one channel, as a viewer who may read what it saw reads them.
#[derive(Debug, Clone)]
pub struct PrivateNotesIn {
    pub channel: ChannelView,
    pub notes: Vec<Note>,
    /// The digest of the agent's private chain there.
    pub digest: Option<Digest>,
}

/// What a session's view lists of an agent's private notes, for whoever may read them.
#[async_trait]
pub trait SessionAgentNotes {
    /// The private notes `agent` wrote in the channels of the session the viewer reaches
    /// (`channels`, issues 51 and 233), sorted by the channel's name, channels without any left
    /// out: for a viewer who may read what the agent saw (`ReadContextAgent`). A channel read in
    /// part, which shows no participants, is passed over (issue 655), as is one whose
    /// notes cannot be read, so that one broken document does not hide the others.
    ///
    /// # Errors
    /// `Forbidden` if the viewer may not read what the agent saw.
    async fn private_notes_of(&self, agent: AgentId) -> ViewResult<Vec<PrivateNotesIn>>;
}

#[async_trait]
impl SessionAgentNotes for SessionView {
    async fn private_notes_of(&self, agent: AgentId) -> ViewResult<Vec<PrivateNotesIn>> {
        let manager = manager(self.views())?;
        let mut found = Vec::new();
        for channel in self.channels().await {
            // Not a participant there: nothing noted there.
            let Ok(participant) = channel.participant(ActorId::Agent(agent)).await else {
                continue;
            };
            match participant.require_read_context().await {
                Ok(()) => {}
                Err(e @ ViewError::Forbidden { .. }) => return Err(e),
                Err(_) => continue,
            }
            match manager.stored(agent, channel.id()).await {
                Ok(stored) => {
                    let notes = released(&channel, stored.private.current());
                    if !notes.is_empty() {
                        let digest = stored.private.digest();
                        found.push(PrivateNotesIn { channel, notes, digest });
                    }
                }
                Err(e) => warn!(
                    "Reading the private notes of agent {} in channel {} failed: {}",
                    agent,
                    channel.id(),
                    e
                ),
            }
        }
        found.sort_by(|l, r| l.channel.name().as_str().cmp(r.channel.name().as_str()));
        Ok(found)
    }
}

/// Of `notes` of `channel`, those its viewer may read (`ChannelView::may_read_entry`).
fn released(channel: &ChannelView, notes: Vec<Note>) -> Vec<Note> {
    notes.into_iter().filter(|note| channel.may_read_entry(&note.classification)).collect()
}

/// The agent whose work reads `session`, and where the work reads from; `None` for a work of no
/// agent's, or that reads from no place.
fn work_of(session: &SessionView) -> Option<(AgentId, Place)> {
    let views = session.views();
    let ActorId::Agent(agent) = views.context().caller_id else { return None };
    Some((agent, views.viewer().place()?.clone()))
}

/// What a work reads of notes: the reader.
pub(crate) struct WorkNotesReader {
    session: SessionView,
    agent: AgentId,
    here: ChannelId,
    /// The agent's notes in the work's channel, as they were stored when the reader was made.
    own: AgentNotes,
    manager: Arc<NotesManager>,
}

impl WorkNotesReader {
    /// What the work that reads `session` reads of notes; `None` for a work of no agent's, that
    /// reads from no place, or whose agent's notes cannot be read - which is logged.
    pub async fn of_work(session: SessionView, manager: Arc<NotesManager>) -> Option<Self> {
        let (agent, here) = work_of(&session)?;
        let notes = manager.controller(agent, here.channel).await;
        let own = match notes.read(session.views().context()).await {
            Ok(own) => own,
            Err(e) => {
                warn!(agent = %agent, "The notes of an agent could not be read: {e}");
                return None;
            }
        };
        Some(Self { session, agent, here: here.channel, own, manager })
    }
}

#[async_trait]
impl NotesReader for WorkNotesReader {
    fn own(&self, kind: NoteKind) -> &NoteLedger {
        self.own.ledger(kind)
    }

    async fn published_in(&self, channel: ChannelId) -> ViewResult<Vec<PublishedNotes>> {
        self.session.channel(channel).await?.notes().await
    }

    async fn own_private_elsewhere(&self) -> Vec<PrivateNotesElsewhere> {
        let mut found = Vec::new();
        for channel in self.session.channels_taken_part_in(ActorId::Agent(self.agent)).await {
            if channel.id == self.here {
                continue;
            }
            let stored = match self.manager.stored(self.agent, channel.id).await {
                Ok(stored) => stored,
                Err(e) => {
                    warn!(
                        "Reading the private notes of agent {} in channel {} failed: {}",
                        self.agent, channel.id, e
                    );
                    continue;
                }
            };
            let views = self.session.views();
            let notes: Vec<Note> = stored
                .private
                .current()
                .into_iter()
                .filter(|note| {
                    let from = Place {
                        channel: channel.id,
                        classification: note.classification.clone(),
                        session: self.session.privacy(),
                    };
                    views.may_copy_from(&from)
                })
                .collect();
            if !notes.is_empty() {
                found.push(PrivateNotesElsewhere {
                    channel: channel.id,
                    name: channel.name.to_string(),
                    notes,
                    digest: stored.private.digest(),
                });
            }
        }
        found.sort_by(|l, r| l.name.cmp(&r.name));
        found
    }
}

/// What a turn of a work changes of its agent's notes, committed in the work's context: the
/// writer.
pub(crate) struct WorkNotesWriter {
    session: SessionView,
    agent: AgentId,
    /// Where the work reads from, whose channel's notes it changes.
    here: Place,
    /// The writer of the agent's notes in the work's channel.
    notes: Arc<NotesController>,
}

impl WorkNotesWriter {
    /// The notes the work that reads `session` changes, of its agent in its channel; `None` as for
    /// `WorkNotesReader::of_work`.
    pub async fn of_work(session: SessionView, manager: &NotesManager) -> Option<Self> {
        let (agent, here) = work_of(&session)?;
        let notes = manager.controller(agent, here.channel).await;
        Some(Self { session, agent, here, notes })
    }

    /// Refuses `classification` for what the work writes if it may not flow into the work's place.
    fn require_within(&self, classification: &Classification) -> CommitResult<()> {
        let views = self.session.views();
        let within = &self.here.classification;
        if views.confidentiality().may_publish(views.context(), classification, within) {
            return Ok(());
        }
        Err(CommitError::Invalid(format!("a note classified {classification} is above the work")))
    }

    /// The work's channel as the work reads it, running or not.
    ///
    /// # Errors
    /// `Unreachable` if it cannot be read.
    async fn channel(&self) -> CommitResult<ChannelView> {
        self.session.channel(self.here.channel).await.map_err(CommitError::Unreachable)
    }

    /// Refuses a note to be reclassified as `classification` unless the policy lets its author -
    /// the work's agent - (`ReclassifyNote`), with the attributes of `channel`, the work's,
    /// and the classification is within the work's.
    async fn require_reclassify(
        &self,
        channel: &ChannelView,
        classification: &Classification,
    ) -> CommitResult<()> {
        let views = self.session.views();
        let attributes = &channel.document().security_attributes;
        let author = ActorId::Agent(self.agent);
        let verb = Verb::Custom(&RECLASSIFY);
        let reclassify = ActionType::Authored { what: "note", verb, author, holder: attributes };
        let what = || format!("reclassifying a note as {classification}");
        views
            .access_policy()
            .require(views.context(), reclassify, |refused| CommitError::Refused {
                what: what(),
                refused,
            })
            .await?;
        self.require_within(classification)
    }

    /// Refuses `changes` unless every one is the work's to make on `notes` (see `commit`).
    async fn check(
        &self,
        channel: &ChannelView,
        notes: &AgentNotes,
        changes: &[NoteChange],
    ) -> CommitResult<()> {
        let mut standing: HashSet<(NoteKind, NoteId)> = HashSet::new();
        for kind in [NoteKind::Public, NoteKind::Private] {
            standing.extend(notes.ledger(kind).current().into_iter().map(|note| (kind, note.id)));
        }
        let mut added: HashSet<(NoteKind, NoteId)> = HashSet::new();
        let changing = |standing: &HashSet<(NoteKind, NoteId)>, kind, id: &NoteId| {
            if standing.contains(&(kind, *id)) {
                return Ok(());
            }
            Err(CommitError::Invalid(format!("there is no note #{id} to change")))
        };
        for NoteChange { kind, change } in changes {
            let kind = *kind;
            match change {
                Change::Add { id, classification, .. } => {
                    if !notes.ledger(kind).is_new(*id) || !added.insert((kind, *id)) {
                        return Err(CommitError::Invalid(format!("note #{id} is no new one")));
                    }
                    self.require_within(classification)?;
                    standing.insert((kind, *id));
                }
                Change::Update { id, classification, .. } => {
                    changing(&standing, kind, id)?;
                    self.require_within(classification)?;
                }
                Change::Remove { id } => {
                    changing(&standing, kind, id)?;
                    standing.remove(&(kind, *id));
                }
                Change::Reclassify { id, classification } => {
                    changing(&standing, kind, id)?;
                    self.require_reclassify(channel, classification).await?;
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl Committing<NoteChange> for WorkNotesWriter {
    /// Applies `changes` to the notes of the work's agent in the work's channel as they are stored
    /// now, if every one is the work's to make: a new note of a number reserved and never given in
    /// its ledger, nor added before in `changes`; a note changed that stands or was added before in
    /// `changes`; each classified within the work, and reclassified as the policy lets its author.
    /// Judged under the lock of the notes, on the notes as `NotesController::apply` reads them
    /// there. Judged again where another process changed them meanwhile. Announced to the readers
    /// of the channel.
    async fn commit(&self, changes: Vec<NoteChange>, after: MessageId) -> CommitResult<()> {
        let views = self.session.views();
        let channel = self.channel().await?;
        self.notes
            .apply(views.context(), after, channel.document(), |notes| {
                let (channel, changes) = (&channel, changes.clone());
                async move {
                    self.check(channel, &notes, &changes).await?;
                    Ok(changes)
                }
            })
            .await
    }
}

#[async_trait]
impl NotesWriter for WorkNotesWriter {
    async fn reserve_id(&self, kind: NoteKind) -> StoreResult<NoteId> {
        self.notes.reserve_id(self.session.views().context(), kind).await
    }

    async fn may_reclassify(&self, classification: &Classification) -> bool {
        match self.channel().await {
            Ok(channel) => self.require_reclassify(&channel, classification).await.is_ok(),
            Err(_) => false,
        }
    }
}
