//! The procedures of a channel (issue 593): creating a channel with its founders,
//! deleting and restoring it, building again the channels left out as their session started, and
//! reclassifying one.
//!
//! Each locks the channels it changes exclusively (`Key::Channel`) and the participants it takes in
//! or lets go; each but building again, which opens no session, is a procedure within its session
//! (`InSession`), which reaches it for its caller and locks it - shared where it runs, exclusively
//! where it does not -, and none starts it (issue 659). Each carries the change out by the services
//! of the kernel, the session's controller and, where the session runs, its loop, which runs the
//! channels: asked first, in the order of issue 304, then one step after the other, each that can
//! be set back undone by its compensation if a later one fails - not what deleting a channel
//! deleted of its scope, nor whom restoring it let go. Whoever takes someone into a channel or lets
//! them go holds it shared (`participant`), so that neither crosses a channel being made, deleted,
//! restored, built again or reclassified.

use super::holder::{self, Cascaded};
use super::in_session::{ChannelAt, InSession, Reach, Reaching, SessionAt};
use super::participant::{let_go_out_of, let_go_out_of_stopped, take_in, Entry};
use crate::kernel::Kernel;
use crate::session::channel::ChannelLoop;
use crate::session::{
    require_classification, unavailable, ChannelRun, ChannelSpec, SessionError, SessionLoop,
};
use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::error::describe_chain;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ChannelId, HistoryAccess, Participant, ThreadId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::lock::Key;
use caelumora_domain::removal::Removal;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_domain::template::InternalActorTemplate;
use caelumora_domain::value::language::Language;
use caelumora_domain::value::name::Name;
use caelumora_entity::compensation::CompensationLog;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_locks::{Conflict, Locked, Locks, Procedure};
use caelumora_security::{ActionType, Enforcement, SecurityContext};
use caelumora_store::Deleted;
use std::iter;
use std::sync::Arc;
use tracing::{debug, info};

/// Creates a channel in a session on behalf of `context`, running or not, with its founders - its
/// participants, the creator first if in the session -, who join it by the one way in once it is
/// listed (`participant::take_in`); taken back if one cannot. Holds the channel, its id chosen
/// before it is built, until it is complete, so that nobody takes someone into it before its
/// founders. Where the session does not run, the channel is built as it starts, as one taken in
/// there starts then: one whose components or founder cannot be built is left out then (issue
/// 463), where building it in a session that runs fails and takes it back (issue 659).
pub struct Create {
    context: SecurityContext,
    session: SessionId,
    /// Chosen before it is built, so that it is held before anyone can find it.
    id: ChannelId,
    spec: ChannelSpec,
}

impl Create {
    /// Creates the channel `spec` asks for in `session` on behalf of `context`.
    pub fn new(context: &SecurityContext, session: SessionId, spec: ChannelSpec) -> Self {
        Self { context: context.clone(), session, id: ChannelId::new(), spec }
    }
}

procedure_in_session!(Create);

#[async_trait]
impl InSession for Create {
    type Plan = ();
    type Output = ChannelId;

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    /// The founders it may take in: the creator and those `spec` names.
    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        locks.exclusive(Key::Channel(self.session, self.id))?;
        let founders =
            iter::once(self.context.caller_id).chain(self.spec.participants.iter().copied());
        for founder in founders {
            locks.exclusive(Key::Participant(self.session, founder))?;
        }
        Ok(())
    }

    /// Asked before anything is stored (`asked_for`); then the channel stored by its lifecycle
    /// (`SessionManager::channel_lifecycle`) with the group of its participants, its dependent
    /// part, made first in the kernel's name so that whoever it lets read the channel
    /// hears it created (`CreateChannel`, asked by the lifecycle and the store), and announced as
    /// created, listed in the session last - which asks whether
    /// `context` may change it (`UpdateSession`) - and, where the session runs, run, each step
    /// taken back by `log`, the last first, if a later one fails: stopped, taken off the session's
    /// list, marked deleted and announced so, and purged with its dependents (its state with what
    /// its actors kept in it, its attachments, the plugins' dependents) and its group, in
    /// the kernel's name, its creation being permitted. Its founders
    /// join it by the one way in once it is listed (`participant::take_in`, issue 420) - where the
    /// session does not run, its state taken over as it is found (`ChannelAt::stopped`) -, so that
    /// its history records them as anyone who joins later.
    ///
    /// # Errors
    /// As `asked_for`; `StoreError::NameTaken` if the session has a channel of that name (issue
    /// 250), `StoreError::PermissionDenied` if `context` may not create it or change the session;
    /// whatever taking a founder in and, where the session runs, building it report.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<ChannelId, SessionError> {
        let Self { context, session: session_id, id, spec } = self;
        let sessions = kernel.session_manager();
        let of = session.controller().load();
        let (mut document, founders) = asked_for(kernel, &of, &context, id, spec).await?;
        // With its group, made first, so that whoever it lets read the channel hears it created.
        sessions.channel_lifecycle().create(&context, &mut document).await?;
        {
            // Announced as deleted, as it was announced created, and purged with its dependents
            // once a channel that runs is stopped, which is recorded after it. Its dependents are
            // its state, made as it is built or taken over, with what its actors keep in it, its
            // attachments and the plugins' dependents.
            let (sessions, made) = (Arc::clone(sessions), document.clone());
            log.record("storing a channel", async move {
                Ok(sessions.channel_lifecycle().discard(&made).await?)
            });
        }
        session.controller().add_channel(&context, id).await?;
        {
            let session = Arc::clone(session.controller());
            log.record("listing a channel", async move {
                Ok(session.remove_channel(&SecurityContext::system(), id).await?)
            });
        }
        let channel = match &session {
            SessionAt::Running(running) => {
                let channel = running.add_channel(&document).await?;
                let running = Arc::clone(running);
                log.record("starting a channel", async move {
                    running.remove_channel(id).await;
                    Ok(())
                });
                ChannelAt::Running(channel)
            }
            SessionAt::Stopped(_) => {
                let controller = kernel.session_manager().channel_controller(document.clone());
                ChannelAt::stopped(kernel, controller.await).await?
            }
        };
        let into = Some((&channel, HistoryAccess::None, ThreadId::line(id)));
        for founder in founders {
            let founding = Entry::Founding;
            take_in(log, kernel, &session, &context, locks, founder, founding, into).await?;
        }
        info!("Channel {}/{} created in session {}", document.name, id, session_id);
        Ok(id)
    }
}

/// The channel `spec` asks for, built as `id` and empty, with its founders - its participants, the
/// creator first if in the session -, once it is asked whether it can be and `context` may create
/// it in `session`, as its document is now (issue 09). The channel is a document of its own (issue
/// 70), belonging to the session's owner, like the session's others, its components built in that
/// owner's name (issue 321). In the order of issue 304: what `spec` asks for is validated - the
/// component bundles it names read in the name of `context`, who names them -, then creating the
/// channel is asked, then its founders' admission; the store asks again as it stores (issue 312).
/// Stores nothing.
///
/// # Errors
/// - `ValueError` if its name is no name or its language no tag.
/// - [`SessionError`] if `spec` asks for something that cannot be: components that make no
///   moderator, or name bundles `context` may not read, or a participant who is not one of the
///   session's.
/// - `StoreError::PermissionDenied` if `context` may not create the channel.
/// - `ChannelError::OutOfScope` or `NotCleared` for a founder who may not take part.
async fn asked_for(
    kernel: &Kernel,
    session: &Session,
    context: &SecurityContext,
    id: ChannelId,
    spec: ChannelSpec,
) -> Result<(Channel, Vec<ActorId>)> {
    let name = Name::new(&spec.name)?;
    let language = Language::optional(spec.language.as_deref())?;
    let classification = spec.classification;
    require_classification(kernel.confidentiality().as_ref(), &classification)?;

    // The creator first, if they take part in the session at all.
    let mut ids = vec![context.caller_id];
    ids.extend(spec.participants);
    let mut participants = Vec::new();
    for actor in ids {
        if participants.iter().any(|p: &Participant| p.actor_id() == actor) {
            continue;
        }
        match session.participants.iter().find(|p| p.actor_id() == actor) {
            Some(participant) => participants.push(participant.clone()),
            None if actor == context.caller_id => {}
            None => {
                let participant = actor;
                return Err(
                    SessionError::NotAParticipant { session: session.id, participant }.into()
                );
            }
        }
    }

    // Components the channel would not take are refused before the verb (issue 337); and whoever
    // names component bundles names only what they may read themselves, though the channel builds
    // them in its owner's name (issue 321): their own request.
    kernel
        .component_builder()
        .require_acceptable(&spec.components, ChannelLoop::COMPONENT_FACETS, context)
        .await
        .map_err(SessionError::InvalidComponents)?;

    let mut channel = Channel::build(
        id,
        session.id,
        session.security_attributes.owner_id,
        name,
        spec.components,
        classification,
        language,
    );
    channel.internal_actors =
        spec.internal_actors.iter().map(InternalActorTemplate::instantiate).collect();
    channel.uses_workspace = spec.uses_workspace;
    // Whether the actor may create it, before anything is asked of the others in it (issues 198,
    // 312): who may not learns nothing of their clearance. The store asks again as it stores.
    kernel
        .access_policy()
        .require(
            context,
            ActionType::create(Channel::KIND, &channel.security_attributes),
            StoreError::PermissionDenied,
        )
        .await?;
    let founders = kernel.actor_directory().resolve_existing(&participants, &channel);
    kernel.participation().require_admitted(context, Some(&channel), &founders.await?).await?;
    Ok((channel, participants.iter().map(Participant::actor_id).collect()))
}

/// Deletes a channel of a session on behalf of `context`, running or not: it is marked, and where
/// it runs, its actors leave and its task ends.
pub struct Delete {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
}

impl Delete {
    /// Deletes channel `channel` of `session` on behalf of `context`.
    pub fn new(context: &SecurityContext, session: SessionId, channel: ChannelId) -> Self {
        Self { context: context.clone(), session, channel }
    }
}

procedure_in_session!(Delete);

#[async_trait]
impl InSession for Delete {
    type Plan = ();
    type Output = bool;

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        locks.exclusive(Key::Channel(self.session, self.channel))
    }

    /// Asked first, in the order of issue 304, whether `context` reaches it as the views reach it
    /// (`SessionAt::listed_channel_for`) - also one that cannot run (issue 463), which its owner
    /// removes so -, then whether they may delete it (`DeleteChannel`); then taken off the
    /// session's list - which asks whether `context` may change it (`UpdateSession`), so that a
    /// refused deletion leaves the channel listed, and running where it ran -, then deleted with
    /// what lies in it (`holder::delete`): marked with the group of its participants, its
    /// dependent part, in the kernel's name, then what lies in its scope deleted as
    /// far as `context` may (issue 320) - not put back if a later step fails -; all of it carries
    /// the channel's mark and comes back with it (issues 178, 469).
    /// If any of it fails, the channel is marked no more and listed again, in the kernel's name -
    /// without what was deleted of its scope, but with its group -, and runs on where it ran. Its
    /// deletion is announced as it is marked, and as it is taken back its restoring. Then it is
    /// stopped, where it runs. `false` if there is no channel the caller reaches, as every deletion
    /// answers (issue 513).
    ///
    /// # Errors
    /// `SessionError::ChannelNotFound` if there is nothing to mark - gone meanwhile, by another
    /// process; `StoreError::PermissionDenied` if `context` may not delete the channel or
    /// change the session; `SessionError::ScopeNotEmpty` if something of its scope is left that
    /// `context` may not delete; whatever else the stores report.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<bool, SessionError> {
        let Self { context, session: session_id, channel: id } = self;
        let Some(channel) = session.listed_channel_for(kernel, &context, id).await? else {
            return Ok(false);
        };
        let deleting = ActionType::delete(Channel::KIND, &channel.security_attributes);
        kernel.access_policy().require(&context, deleting, StoreError::PermissionDenied).await?;
        session.controller().remove_channel(&context, id).await?;
        {
            // Its deletion was permitted: put back in the kernel's name.
            let session = Arc::clone(session.controller());
            log.record("taking a channel off its session's list", async move {
                Ok(session.add_channel(&SecurityContext::system(), id).await?)
            });
        }
        // Gone meanwhile, by another process, if there is nothing to mark.
        let removal = Removal::now(context.caller_id);
        if !holder::delete(log, kernel, &context, channel.as_ref(), &removal).await? {
            return Err(SessionError::ChannelNotFound { session: session_id, channel: id });
        }
        if let SessionAt::Running(running) = &session {
            running.remove_channel(id).await;
        }
        info!(
            "Channel {}/{} deleted from session {} by {}",
            channel.name, id, session_id, context.caller_id
        );
        Ok(true)
    }
}

/// Restores a deleted channel of a session on behalf of `context`, running or not, letting go whom
/// the session let go meanwhile, and starts the channel where the session runs. Holds its
/// participants, so that nobody takes one in or lets one go while it is listed again.
pub struct Restore {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
}

impl Restore {
    /// Restores the deleted channel `channel` of `session` on behalf of `context`.
    pub fn new(context: &SecurityContext, session: SessionId, channel: ChannelId) -> Self {
        Self { context: context.clone(), session, channel }
    }
}

procedure_in_session!(Restore);

#[async_trait]
impl InSession for Restore {
    /// What reading the deleted channel's participants failed at, answered as it is carried out.
    type Plan = Result<(), SessionError>;
    type Output = ();

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    /// Its participants as the deleted channel lists them, read in the kernel's name, in a session
    /// that runs - none for one that is no deleted channel of the session; one that does not run
    /// it holds exclusively, the session and the participants with it.
    async fn enumerate(
        &self,
        kernel: &Kernel,
        running: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        locks.exclusive(Key::Channel(self.session, self.channel))?;
        if running.is_none() {
            return Ok(Ok(()));
        }
        let system = SecurityContext::system();
        let read = kernel.entity_stores().channels.get_deleted(&system, self.channel).await;
        let deleted = match read.optional() {
            Ok(deleted) => deleted.filter(|deleted| deleted.entity.session_id == self.session),
            Err(error) => return Ok(Err(error.into())),
        };
        for participant in deleted.iter().flat_map(|deleted| &deleted.entity.participants) {
            locks.exclusive(Key::Participant(self.session, participant.actor_id()))?;
        }
        Ok(Ok(()))
    }

    /// Asked first (`to_restore`); then its mark taken away (`holder::restore`) with the group of
    /// its participants, its dependent part, restored first in the kernel's name - so
    /// that whoever it lets read the channel hears it restored, and once it runs, its participants
    /// reach it, whatever of its scope comes back -, asked again by the lifecycle and by the store
    /// (`Restore`), and announced (`SessionManager::channel_lifecycle`), who was let go from the
    /// session while it was deleted (issue 590) let go from it, in the kernel's name and removed by
    /// it, before it is built - where the session does not run, as from a channel of it
    /// (`let_go_out_of_stopped`): out of the document alone of one whose history cannot be read,
    /// its leave recorded once it can be, so that such a channel is restored as it is deleted
    /// (issue 659); where it runs, one whose history cannot be read is refused before anything of
    /// it is stored -, listed in the session again - which asks whether `context` may change it -
    /// and, where the session runs, run from its stored state, else as the session starts. If any
    /// of that fails, it is deleted again with its group, marked as it was, in the kernel's name,
    /// so that it is neither half back nor lost, and a restoring tried again finds what went with
    /// it. What was deleted with it comes back last (issue 178, `holder::restore_lying_in`) - what
    /// cannot is logged, and the channel stays restored.
    ///
    /// # Errors
    /// As `to_restore`; `StoreError::NameTaken` if its name was taken since (issue 250),
    /// `StoreError::PermissionDenied` if `context` may not restore it or change the session;
    /// whatever building it reports where the session runs - where it does not, one that cannot be
    /// built is left out as it starts (issue 463).
    async fn carry_out(
        self,
        read: Result<(), SessionError>,
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        read?;
        let Self { context, session: session_id, channel: id } = self;
        let of = session.controller().load();
        let (deleted, gone) = to_restore(kernel, &of, &context, id).await?;
        let removal = deleted.removal.clone();
        // With its group, restored first, so that whoever it lets read the channel hears it
        // restored; its restoring was permitted: deleted again in the kernel's name.
        let document = holder::restore(log, kernel, &context, deleted).await?;
        // Letting them go was permitted as they left the session: stored in the kernel's name.
        let system = SecurityContext::system();
        let controller = kernel.session_manager().channel_controller(document).await;
        match &session {
            // Built at once: one whose history cannot be read refused as it is taken over, before
            // anything of it is stored, as building it would refuse it.
            SessionAt::Running(_) => {
                let stopped = ChannelAt::stopped(kernel, Arc::clone(&controller)).await?;
                for participant in gone {
                    let_go_out_of(kernel, &stopped, &system, &system, participant).await?;
                }
            }
            // Built as the session starts: one whose history cannot be read restored, as it is
            // deleted - taken over for each one let go, as `let_go_from_session` takes it over.
            SessionAt::Stopped(_) => {
                for participant in gone {
                    let_go_out_of_stopped(kernel, &controller, &system, &system, participant)
                        .await?;
                }
            }
        }
        let document = Channel::clone(&controller.load());
        session.controller().add_channel(&context, id).await?;
        {
            let session = Arc::clone(session.controller());
            log.record("listing a channel", async move {
                Ok(session.remove_channel(&SecurityContext::system(), id).await?)
            });
        }
        if let SessionAt::Running(running) = &session {
            running.add_channel(&document).await?;
        }
        holder::restore_lying_in(kernel, &context, &document, &removal).await;
        info!(
            "Channel {}/{} restored in session {} by {}",
            document.name, id, session_id, context.caller_id
        );
        Ok(())
    }
}

/// The deleted channel `id` of `session`, as its document is now, as `context` may restore it, with
/// whom the session let go while it was deleted (issue 590). In the order of issue 304: it is read
/// as deleted (`ReadDeleted`, as the session lists it no more), then restoring it is asked
/// (`Restore`), then whether those it lists that are still in the session may take part in it
/// again - asked before anything is stored, as of a new channel's founders
/// (`Participation::require_admitted`); the store asks again as it restores it. Stores nothing.
///
/// # Errors
/// `SessionError::ChannelNotFound` if the session has no such deleted channel, `context` may not
/// read it or its purge is begun (issue 496); `StoreError::PermissionDenied` if they may not
/// restore it;
/// `ChannelError::OutOfScope` or `NotCleared` for one who may no longer take part; whatever
/// reading a participant reports.
async fn to_restore(
    kernel: &Kernel,
    session: &Session,
    context: &SecurityContext,
    id: ChannelId,
) -> Result<(Deleted<Channel>, Vec<ActorId>)> {
    // What went with it carries its mark (issue 469); one whose purge is begun is none.
    let lifecycle = kernel.session_manager().channel_lifecycle();
    let of_this = lifecycle.deleted(context, id).await.optional()?;
    let of_this = of_this.filter(|deleted| deleted.entity.session_id == session.id);
    let Some(deleted) = of_this else {
        return Err(SessionError::ChannelNotFound { session: session.id, channel: id }.into());
    };
    let channel = &deleted.entity;
    let restoring = ActionType::restore(Channel::KIND, &channel.security_attributes);
    kernel.access_policy().require(context, restoring, StoreError::PermissionDenied).await?;
    let (staying, gone): (Vec<Participant>, Vec<Participant>) =
        channel.participants.iter().cloned().partition(|p| session.takes_part(p.actor_id()));
    let staying = kernel.actor_directory().resolve_existing(&staying, channel).await?;
    kernel.participation().require_admitted(context, Some(channel), &staying).await?;
    let gone = gone.iter().map(Participant::actor_id).collect();
    Ok((deleted, gone))
}

/// Builds again the channels of a running session left out as it started, their components or
/// their history not to be read (issues 463, 659); nothing for a session that does not run. Asked
/// by whoever opens a session, after opening it - the REST server, as a handler that acts in a
/// channel reaches it (`open_channel`).
pub struct Start {
    session: SessionId,
}

impl Start {
    /// Builds again the channels of `session` left out as it started.
    pub fn left_out(session: SessionId) -> Self {
        Self { session }
    }
}

#[async_trait]
impl Procedure for Start {
    /// Whether there is anything to build again.
    type Plan = bool;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        let Some(running) = kernel.session_register().running(self.session) else {
            return Ok(false);
        };
        let left_out: Vec<ChannelId> = running
            .listed_channels()
            .iter()
            .filter(|(_, run)| matches!(run, ChannelRun::Unavailable(_)))
            .map(|(channel, _)| channel.id)
            .collect();
        for channel in &left_out {
            locks.exclusive(Key::Channel(self.session, *channel))?;
        }
        Ok(!left_out.is_empty())
    }

    /// Holding them - so that nobody lets someone go from one of them meanwhile (issue 590) -,
    /// those that can be read again run from now on (`SessionLoop::add_channel`), the
    /// others stay left out, with why they still cannot run - also one whose store failed, for the
    /// session runs already. Asked as the running session is opened, so logged at `debug!`.
    async fn carry_out(
        self,
        any: bool,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let running = kernel.session_register().running(self.session);
        let (true, Some(running)) = (any, running) else { return Ok(()) };
        let session = running.id();
        for (channel, run) in running.listed_channels() {
            let ChannelRun::Unavailable(_) = run else { continue };
            match running.add_channel(&channel).await.map_err(unavailable) {
                Ok(_) => info!("Channel {} of session {} can be run again", channel.id, session),
                Err(Ok(now)) => {
                    let why = describe_chain(&now);
                    debug!(
                        "Channel {} of session {} still cannot be run: {}",
                        channel.id, session, why
                    );
                    running.hold_unavailable(Channel::clone(&channel), Arc::new(now));
                }
                Err(Err(error)) => debug!(
                    "Channel {} of session {} could not be built again: {:#}",
                    channel.id, session, error
                ),
            }
        }
        Ok(())
    }
}

/// Gives a channel of a session another classification on behalf of `context`, running or not
/// (`reclassify`): who takes someone in is asked whether they are cleared for the classification,
/// and raising it whether every participant is - holding the channel, neither crosses the other.
pub struct Reclassify {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
    classification: Classification,
}

impl Reclassify {
    /// Gives channel `channel` of `session` `classification`, on behalf of `context`.
    pub fn new(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        classification: Classification,
    ) -> Self {
        Self { context: context.clone(), session, channel, classification }
    }
}

procedure_in_session!(Reclassify);

#[async_trait]
impl InSession for Reclassify {
    type Plan = ();
    type Output = ();

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        locks.exclusive(Key::Channel(self.session, self.channel))
    }

    /// # Errors
    /// As `SessionAt::channel_for` and `reclassify`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let locked = locks.locked(Key::Channel(self.session, self.channel))?;
        let Self { context, channel, classification, .. } = self;
        let channel = session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
        reclassify(kernel, &locked, &channel, &context, classification).await
    }
}

/// Reclassifies `channel` as `classification` on behalf of `context` (issue 133), running or not:
/// asked as `ReclassifyChannel` - its owner's -, the classification checked as one that can be
/// given at all, and whether every participant its document lists is cleared for it - raised above
/// one, the channel would show them what they may not see: refused rather than anyone removed -,
/// whether their actor runs or not, an internal actor of the channel not asked, as nothing clears
/// it (issue 659) - one that no longer exists passed over, one that cannot be resolved, its
/// personality gone, failing it, as creating and restoring a channel resolve its participants. Then
/// stored by the controller of its document (`UpdateChannel`, asked by the store) and by that of
/// its state, which fits every message into it (`ChannelStateController::fit`), announced as the
/// channel's own word to its participants where it runs (`ChannelLoop::fit`): the agents in the
/// channel carry what they know into what they write next, so lowering it releases what is in it,
/// and raising it changes nothing already written.
///
/// A turn that is running keeps the classification it began with. What it saw is released by
/// nobody, so lowering a channel that runs ends it (issue 141): once stored, the channel's turns
/// are cancelled and the channel kept quiet, as cancelling does (`ChannelLoop::cancel_actors`).
/// Each agent then finds at its next step that its turn does not flow into the channel any more
/// and gives it up (`GivenUpReason::Lowered`) instead of taking it over. Lowered means: what the
/// channel held, classified as it was, may not be put into it as it is now
/// (`ConfidentialityPolicy::may_publish`, in `context`'s name) - a question, not a permission.
///
/// # Errors
/// `ChannelError::Forbidden` if `context` may not reclassify the channel,
/// `SessionError::ClassificationRefused` if `classification` names compartments that are not
/// configured, `ChannelError::NotCleared` if it is raised above a participant; what resolving a
/// participant reports (`ActorDirectory::resolve_existing`); whatever storing it reports - but
/// the fitting of a running channel's history, which its loop logs and stores with the next
/// change, as it does an announcement of a thread; `SessionError::Failed`, its cause `Uncovered`,
/// if `locked`, the proof of the procedure that holds the channel, does not cover it, before its
/// turns are cancelled.
pub(crate) async fn reclassify(
    kernel: &Kernel,
    locked: &Locked<'_>,
    channel: &ChannelAt,
    context: &SecurityContext,
    classification: Classification,
) -> Result<(), SessionError> {
    let document = channel.controller().load();
    let id = document.id;
    // Its own questions ahead, before anything of its participants is asked; asked again as it is
    // stored.
    channel.controller().require_reclassifying(context, &classification).await?;
    let confidentiality = kernel.confidentiality();
    let listed = &document.participants;
    for participant in kernel.actor_directory().resolve_existing(listed, &document).await? {
        kernel.participation().require_cleared(&participant, context, &classification)?;
    }
    channel.controller().set_classification(context, classification.clone()).await?;
    let lowered = !confidentiality.may_publish(context, &document.classification, &classification);
    if let (true, ChannelAt::Running(running)) = (lowered, channel) {
        running.cancel_actors(locked, None)?;
    }
    let announced = match channel {
        ChannelAt::Running(running) => running.fit(classification.clone()).await,
        ChannelAt::Stopped(..) => false,
    };
    // The document is classified anew, so the history follows it whether or not a loop announced
    // it - one that stopped meanwhile did not. Fitted twice, should the loop end after recording
    // and before it answered, nothing changes the second time.
    if !announced {
        channel.state().fit(&classification).await.stored?;
    }
    info!(channel = %id, %classification, lowered, by = %context.caller_id, "Channel reclassified");
    Ok(())
}

/// A channel is a holder the cascade goes through: what lies in its scope goes with it.
///
/// It is purged with its session, which holds its scope, as a dependent of it
/// (`Dependent<Session>`).
impl Cascaded for Channel {
    type Error = SessionError;

    fn lifecycle(kernel: &Kernel) -> &Arc<Lifecycle<Channel>> {
        kernel.session_manager().channel_lifecycle()
    }
}

#[cfg(test)]
mod tests {
    use super::{Create, Delete, Reclassify, Restore};
    use crate::kernel::Kernel;
    use crate::lock::testing::{waits_for, Held};
    use crate::session::channel::ChannelLoop;
    use crate::session::testing::{create, history_of, owned_kernel, rejection, spec, test_kernel};
    use crate::session::{ChannelSpec, SessionError};
    use crate::testing::{TestKernel, World};
    use caelumora_domain::actor::{ActorEvent, ActorId, Rejection};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Personality;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{Channel, ChannelId, ChannelState, Participant, ThreadId};
    use caelumora_domain::confidentiality::{
        Classification, Compartment, Compartments, Confidentiality,
    };
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::history::Reader;
    use caelumora_domain::lock::Key;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::security::{Grant, Subject};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::Stored;
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::Policies;
    use caelumora_security::{AccessPolicy, ActionType, SecurityContext, Verb};
    use caelumora_store::testing::{record_users, stored_agent};
    use caelumora_store::Persistence;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// Reclassifying, deleting and restoring a channel hold it exclusively - each waits for whoever
    /// takes someone into it or lets them go, who holds it shared -; restoring holds its
    /// participants, and creating one its founders.
    #[tokio::test]
    async fn the_procedures_of_a_channel_hold_it_and_the_participants_they_change() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        let bob = ActorId::User(world.bob);

        let held = Held::key(&executor, Key::Channel(id, main), false).await;
        let internal = Classification::general(Confidentiality::Internal);
        let reclassifying = Reclassify::new(&alice, id, main, internal);
        waits_for(held, &executor, reclassifying).await.expect("reclassified once let go");

        let held = Held::key(&executor, Key::Channel(id, main), false).await;
        let deleting = Delete::new(&alice, id, main);
        assert!(waits_for(held, &executor, deleting).await.unwrap(), "deleted once let go");

        let held = Held::key(&executor, Key::Channel(id, main), false).await;
        let restoring = Restore::new(&alice, id, main);
        waits_for(held, &executor, restoring).await.expect("restored once it is let go");
        executor.run(Delete::new(&alice, id, main)).await.unwrap();

        let held = Held::key(&executor, Key::Participant(id, bob), true).await;
        let restoring = Restore::new(&alice, id, main);
        waits_for(held, &executor, restoring).await.expect("restored once bob is let go");

        let held = Held::key(&executor, Key::Participant(id, bob), true).await;
        let creating = Create::new(&alice, id, spec("side", vec![bob]));
        waits_for(held, &executor, creating).await.expect("created once its founder is let go");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issue 659: a channel is created with its founders, reclassified, deleted and restored in a
    /// session that does not run, without starting it - its founders' joins and its fitting
    /// recorded in its history at once -, and runs as the session opens again.
    #[tokio::test]
    async fn a_channel_is_created_deleted_and_restored_in_a_session_that_does_not_run() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let id = session.id();
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let procedures = world.kernel.procedures();
        let not_started = async || !world.kernel.stop_session(&alice, id).await.unwrap();
        let listed = async |channel| {
            let sessions = &world.kernel.entity_stores().sessions;
            sessions.get(&alice, id).await.unwrap().channels.contains(&channel)
        };
        let (hers, his) = (ActorId::User(world.alice), ActorId::User(world.bob));

        let creating = Create::new(&alice, id, spec("side", vec![his]));
        let side = procedures.run(creating).await.expect("created");
        assert!(not_started().await, "not started to create it");
        assert!(listed(side).await, "listed in the session");
        let history = world.kernel.history_store();
        let attending = history.attending(side).await.unwrap();
        let line = BTreeSet::from([ThreadId::line(side)]);
        assert_eq!(attending.get(&hers), Some(&line), "she founds it");
        assert_eq!(attending.get(&his), Some(&line), "and bob");

        let internal = Classification::general(Confidentiality::Internal);
        procedures.run(Reclassify::new(&alice, id, side, internal)).await.expect("raised");
        let public = Classification::general(Confidentiality::Public);
        procedures.run(Reclassify::new(&alice, id, side, public.clone())).await.expect("lowered");
        assert!(not_started().await, "nor to reclassify it");
        let channels = &world.kernel.entity_stores().channels;
        assert_eq!(channels.get(&alice, side).await.unwrap().classification, public, "stored");
        let stored = world.kernel.state_store().get::<ChannelState>(side).await.unwrap().unwrap();
        let fitted = stored.history().from(Position::START).any(|node| {
            matches!(
                node.entry.event(),
                ActorEvent::ChannelFitted { channel } if *channel == public
            )
        });
        assert!(fitted, "its history fitted into it, stored");

        assert!(procedures.run(Delete::new(&alice, id, side)).await.expect("deleted"));
        assert!(not_started().await, "nor to delete it");
        assert!(!listed(side).await, "no longer listed");
        assert!(channels.get_deleted(&alice, side).await.is_ok(), "marked deleted");

        procedures.run(Restore::new(&alice, id, side)).await.expect("restored");
        assert!(not_started().await, "nor to restore it");
        assert!(listed(side).await, "listed again");
        let session = world.kernel.open_session(&alice, id).await.unwrap();
        assert!(session.channel(side).is_some(), "run as the session opens");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// A channel whose participant no longer exists is restored all the same: whoever cannot be
    /// read is not asked whether they may take part (`ActorDirectory::resolve_existing`), and
    /// rests in it.
    #[tokio::test]
    async fn a_channel_is_restored_without_asking_of_a_participant_that_no_longer_exists() {
        let kernel = test_kernel();
        let ctx = SecurityContext::default();
        let owner = ActorId::User(UserId::new());
        let helper =
            stored_agent(kernel.entity_stores(), "helper", make_personality("plain"), owner).await;
        let agent = ActorId::Agent(helper.id);
        let mut session = make_session("hers", UserId::new());
        session.participants = vec![Participant::Agent(helper.id)];
        let session = create(&kernel, &ctx, session).await.unwrap();
        let id = session.create_channel(&ctx, spec("side", vec![agent])).await.unwrap().id();
        assert!(session.delete_channel(&ctx, id).await.unwrap());
        assert!(kernel.agent_manager().delete(&ctx, helper.id).await.unwrap());

        let restored = session.restore_channel(&ctx, id).await.expect("restored all the same");
        assert!(restored.channel().lists(agent), "it rests in it");
        assert!(!restored.participant_ids().contains(&agent), "not run");
    }

    /// Issue 645: a channel is founded by the participant acting (`caller_id`), not by whoever
    /// caused the chain - an agent asked by its owner founds it, not the owner, who is for the
    /// record.
    #[tokio::test]
    async fn a_channel_is_founded_by_the_participant_acting() {
        let kernel = TestKernel::default().build();
        let alice = make_user("alice");
        let hers = ActorId::User(alice.id);
        let ctx = SecurityContext::new(hers);
        let personality = make_personality("plain");
        let helper = stored_agent(kernel.entity_stores(), "helper", personality, hers).await;
        let agent = ActorId::Agent(helper.id);
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let session = create(&kernel, &ctx, session).await.unwrap();

        let asked_by_her = ctx.next(agent, hers, hers);
        let creating = Create::new(&asked_by_her, session.id(), spec("side", vec![]));
        let side = kernel.procedures().run(creating).await.expect("created");
        let founded = kernel.entity_stores().channels.get(&ctx, side).await.unwrap();
        let founders: Vec<ActorId> =
            founded.participants.iter().map(Participant::actor_id).collect();
        assert_eq!(founders, [agent], "the agent acting, not alice who asked it");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// A channel whose founder cannot join - asked again as they join, after its state was made and
    /// its creator joined - is taken back with its state, in a session that does not run.
    #[tokio::test]
    async fn a_channel_taken_back_leaves_no_state_in_a_session_that_does_not_run() {
        taken_back_leaves_no_state(false).await;
    }

    /// As `a_channel_taken_back_leaves_no_state_in_a_session_that_does_not_run`, in a session that
    /// runs, the channel stopped before its state goes.
    #[tokio::test]
    async fn a_channel_taken_back_leaves_no_state_in_a_session_that_runs() {
        taken_back_leaves_no_state(true).await;
    }

    /// Creates a channel whose agent founder cannot join, in a session that runs if `running`, and
    /// asserts that it was made and taken back, nothing of its state left.
    async fn taken_back_leaves_no_state(running: bool) {
        let refusing = Arc::new(RefusingAJoin::default());
        let access_policy: Arc<dyn AccessPolicy> = Arc::<RefusingAJoin>::clone(&refusing);
        let store = Persistence::in_memory(Policies::by_default_rules(access_policy));
        let kernel = TestKernel { store, ..Default::default() }.build();
        let alice = make_user("alice");
        let hers = ActorId::User(alice.id);
        let ctx = SecurityContext::new(hers);
        let personality = make_personality("plain");
        let helper = stored_agent(kernel.entity_stores(), "helper", personality, hers).await;
        let agent = ActorId::Agent(helper.id);
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let session = create(&kernel, &ctx, session).await.unwrap();
        let session_id = session.id();
        if !running {
            drop(session);
            kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
        }

        let mut events = kernel.event_bus().subscribe_all();
        refusing.armed.store(true, Ordering::SeqCst);
        let creating = Create::new(&ctx, session_id, spec("side", vec![agent]));
        let refused = kernel.procedures().run(creating).await;
        assert!(refused.is_err(), "its founder cannot join (running: {running})");
        let changes: Vec<(ChannelId, EntityChange)> = events
            .drain()
            .await
            .iter()
            .filter_map(|e| e.about::<Channel>())
            .filter(|((session, _), _)| *session == session_id)
            .map(|((_, channel), change)| (channel, change.clone()))
            .collect();
        let Some((id, EntityChange::Created)) = changes.first().cloned() else {
            panic!("the channel was made before its founder was refused: {changes:?}");
        };
        assert!(
            changes.contains(&(id, EntityChange::Deleted)),
            "and taken back (running: {running}): {changes:?}"
        );
        let history = kernel.history_store();
        let page = history.page(id, &Reader::Channel, Position::START, None, 100, None);
        let events = page.await.expect("its history is read").events().count();
        assert_eq!(events, 0, "her join and leave gone with it (running: {running})");
        let state = kernel.state_store().get::<ChannelState>(id).await.unwrap();
        assert!(state.is_none(), "no state left (running: {running})");
        kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// Allows everything but, once armed, a personality read after the first two - resolving an
    /// agent as a founder and admitting it -: what its join reads again.
    #[derive(Debug, Default)]
    struct RefusingAJoin {
        armed: AtomicBool,
        read: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl AccessPolicy for RefusingAJoin {
        async fn check(&self, _: &SecurityContext, action: ActionType<'_>) -> bool {
            let personality = matches!(
                action,
                ActionType::Entity { kind, verb: Verb::Get, .. } if kind == Personality::KIND
            );
            if !personality || !self.armed.load(Ordering::SeqCst) {
                return true;
            }
            self.read.fetch_add(1, Ordering::SeqCst) < 2
        }
    }

    /// The author of a message reclassifies it, nobody else - told so -, and one not there is not
    /// found (issues 239, 304, 567).
    #[tokio::test]
    async fn a_message_is_reclassified_by_its_author() {
        let hr = Hr::with_a_message_of_each().await;
        let as_alice = hr.channel.user_actor(hr.alice).unwrap();
        let as_bob = hr.channel.user_actor(hr.bob).unwrap();
        let released = classified(Confidentiality::Internal, &["hr", "finance"]);

        as_bob
            .reclassify_message(hr.bobs, released.clone())
            .await
            .expect("the author releases their message");
        let mut bobs_events = as_bob.watch();
        as_bob
            .reclassify_message(hr.alices, released.clone())
            .await
            .expect("sent: the channel decides");
        assert_eq!(
            rejection(&mut bobs_events).await,
            (Some(hr.alices), Rejection::Forbidden),
            "not another's, and he is told (issue 304)"
        );
        let mut alices_events = as_alice.watch();
        let missing = MessageId::new();
        as_alice
            .reclassify_message(missing, released.clone())
            .await
            .expect("sent: the channel decides");
        assert_eq!(
            rejection(&mut alices_events).await,
            (Some(missing), Rejection::MessageNotFound),
            "no such message, and she is told (issue 567)"
        );
        classified_as(&hr.channel, hr.bobs, &released).await;
        hr.stop().await;
    }

    /// The owner of a channel reclassifies it, nobody else: what was said in it is released with
    /// it, but for what was released already - announced to its participants, as the channel
    /// records it (issue 650).
    #[tokio::test]
    async fn a_channel_is_reclassified_by_its_owner() {
        let hr = Hr::with_a_message_of_each().await;
        let as_bob = hr.channel.user_actor(hr.bob).unwrap();
        let mut watched = as_bob.watch();
        let released = classified(Confidentiality::Internal, &["hr", "finance"]);
        as_bob.reclassify_message(hr.bobs, released.clone()).await.expect("his own");
        classified_as(&hr.channel, hr.bobs, &released).await;

        let lowered = classified(Confidentiality::Internal, &["hr"]);
        let bob = SecurityContext::new(ActorId::User(hr.bob));
        assert!(
            hr.channel.reclassify_by_procedure(&bob, lowered.clone()).await.is_err(),
            "only the owner reclassifies the channel"
        );
        let alice = SecurityContext::new(ActorId::User(hr.alice));
        let nowhere = classified(Confidentiality::Internal, &["nowhere"]);
        let reclassifying = Reclassify::new(&alice, hr.session, hr.channel.id(), nowhere);
        let refused = hr.kernel.procedures().run(reclassifying).await;
        assert!(
            matches!(refused, Err(SessionError::ClassificationRefused(_))),
            "a compartment not configured, refused as creating a channel refuses it: {refused:?}"
        );
        hr.channel
            .reclassify_by_procedure(&alice, lowered.clone())
            .await
            .expect("the owner lowers it");
        assert_eq!(hr.channel.classification(), lowered);
        let stored = hr.kernel.entity_stores().channels.get(&alice, hr.channel.id()).await.unwrap();
        assert_eq!(stored.classification, lowered, "stored");
        let history = hr.channel.history().await;
        let classification_of =
            |id| history.iter().find(|m| m.id == id).map(|m| m.classification.clone()).unwrap();
        assert_eq!(classification_of(hr.bobs), released, "what was released stays released");
        assert_eq!(classification_of(hr.alices), lowered, "the rest is released with the channel");
        let fitted = time::timeout(Duration::from_secs(5), async {
            loop {
                let shown = watched.recv().await.expect("bob follows the channel");
                if let ActorEvent::ChannelFitted { channel } = shown.event {
                    break (channel, shown.context.sender_id, shown.context.position.is_some());
                }
            }
        });
        assert_eq!(
            fitted.await.expect("announced"),
            (lowered, ActorId::System, true),
            "to its users, in the system's name, as it is recorded"
        );
        hr.stop().await;
    }

    /// Channel "hr" of alice's session, confidential in compartment "hr", with bob in it and a
    /// message said by each: what reclassifying is tried on.
    struct Hr {
        kernel: Arc<Kernel>,
        session: SessionId,
        channel: Arc<ChannelLoop>,
        alice: UserId,
        bob: UserId,
        bobs: MessageId,
        alices: MessageId,
    }

    impl Hr {
        /// The channel, once both messages are in its history.
        async fn with_a_message_of_each() -> Self {
            let compartments = Compartments::new([
                (Compartment::new("hr"), vec![]),
                (Compartment::new("finance"), vec![]),
            ])
            .unwrap();
            let kernel = owned_kernel(ConfidentialityRules::new(compartments));
            let (alice, bob) = (make_user("alice"), make_user("bob"));
            let bob_id = ActorId::User(bob.id);
            let alice_ctx = SecurityContext::new(ActorId::User(alice.id));
            let mut session = make_session("hers", alice.id);
            session.security_attributes =
                session.security_attributes.clone().granting(Subject::Actor(bob_id), Grant::Read);
            session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
            let session = create(&kernel, &alice_ctx, session).await.unwrap();
            let spec = ChannelSpec {
                classification: classified(Confidentiality::Confidential, &["hr"]),
                ..spec("hr", vec![bob_id])
            };
            let channel = session.create_channel(&alice_ctx, spec).await.unwrap();
            for (user, text) in [(bob.id, "from bob"), (alice.id, "from alice")] {
                let actor = channel.user_actor(user).unwrap();
                let said = actor.send_message(None, Some(text.to_string()), None, Vec::new());
                said.await.unwrap();
            }
            let history = history_of(&channel, 2).await;
            // Two users' messages arrive in either order.
            let id_of = |history: &[Message], text: &str| {
                history.iter().find(|m| m.content.as_deref() == Some(text)).map(|m| m.id).unwrap()
            };
            let bobs = id_of(&history, "from bob");
            let alices = id_of(&history, "from alice");
            Self {
                kernel,
                session: session.id(),
                channel,
                alice: alice.id,
                bob: bob.id,
                bobs,
                alices,
            }
        }

        /// Stops the session.
        async fn stop(&self) {
            self.kernel.stop_session(&SecurityContext::system(), self.session).await.unwrap();
        }
    }

    /// `level` with `compartments`.
    fn classified(level: Confidentiality, compartments: &[&str]) -> Classification {
        Classification::new(level, compartments.iter().map(|c| Compartment::new(*c))).unwrap()
    }

    /// Waits until the message `id` of `channel` is classified `classification`.
    async fn classified_as(channel: &ChannelLoop, id: MessageId, classification: &Classification) {
        let classified = async || {
            let message = channel.message(id).await;
            message.is_some_and(|m| m.classification == *classification).then_some(())
        };
        let what = format!("message {id} classified {classification}");
        eventually(Duration::from_secs(5), &what, classified).await;
    }
}
