//! The procedures of a participant (issue 593): taking someone into a session - and
//! into a channel of it -, or a participant of a channel into a further thread of it (issue 602),
//! added or joining, letting them go, removed or leaving, from the session with every channel of
//! it, from one channel or from one thread, and following an agent's deletion and restoring in the
//! channels that list it.
//!
//! Each locks the participant exclusively (`Key::Participant`) and the channels it changes shared.
//! Taking in and letting go are procedures within the session (`InSession`), which reaches it for
//! their caller and locks it, shared where it runs, exclusively where it does not; both change its
//! documents and its channels' histories where it does not run, without starting it (issue 659);
//! following, which opens none, locks the running sessions shared with their participants. Each
//! asks what the change asks - whoever acts across the session and its channels enforces it, as
//! `Participation` and the access policy decide (SECURITY.md) -, stores it by the controllers of
//! the session and the channels, which announce it, and has the loops start and end the actors
//! (`ChannelLoop::add_actor`, `remove_actor`); it holds what it locked until `run` has carried the
//! change out - an actor started and its join announced, an actor ended and its leave announced -,
//! so that nobody takes the same participant in or lets them go meanwhile.

use super::in_session::{ChannelAt, InSession, Reach, Reaching, SessionAt};
use crate::kernel::Kernel;
use crate::session::channel::{
    history_start, ChannelController, ChannelError, ChannelLoop, ResolvedParticipant,
};
use crate::session::{ChannelRun, SessionError, SessionLoop, Unavailable};
use anyhow::{Error, Result};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::{Channel, ChannelId, HistoryAccess, Participant, ThreadId};
use caelumora_domain::lock::Key;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResult, Stored};
use caelumora_entity::compensation::{all_or_nothing, CompensationLog};
use caelumora_locks::{Conflict, Locked, Locks, Procedure};
use caelumora_security::{ActionType, Enforcement, SecurityContext, JOIN, OPEN_THREAD};
use futures::future;
use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::slice;
use std::sync::Arc;
use tracing::{info, warn};

/// Takes a participant into a session, and into a channel of it at once if one is named - added
/// by whoever may change them, or joining by their own act -, the session running or not: one that
/// does not run is not started (issue 659). Reached (`InSession`) by reading it for who adds, and
/// for who joins by joining it or reading it (`Reaching::Joining`).
pub struct TakeIn {
    context: SecurityContext,
    session: SessionId,
    participant: ActorId,
    coming_in: ComingIn,
}

/// How a participant is taken in, and into which channel.
enum ComingIn {
    /// Added by whoever may change the session and the channel, given as much of its history.
    Added(Option<(ChannelId, HistoryAccess)>),
    /// Joining by their own act, where the access lists let them.
    Joining(Option<ChannelId>),
}

impl TakeIn {
    /// Takes `participant` into `session` on behalf of `context`, who may change it, and into the
    /// channel `into`, seeing as much of its history as granted (`take_in`).
    pub fn added(
        context: &SecurityContext,
        session: SessionId,
        participant: ActorId,
        into: Option<(ChannelId, HistoryAccess)>,
    ) -> Self {
        Self { context: context.clone(), session, participant, coming_in: ComingIn::Added(into) }
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - into `session` by their
    /// own act, and into the channel `into` (`take_in`).
    pub fn joining(
        context: &SecurityContext,
        session: SessionId,
        participant: ActorId,
        into: Option<ChannelId>,
    ) -> Self {
        Self { context: context.clone(), session, participant, coming_in: ComingIn::Joining(into) }
    }
}

procedure_in_session!(TakeIn);

#[async_trait]
impl InSession for TakeIn {
    type Plan = ();
    type Output = ();

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: self.coming_in.reaching() }
    }

    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        locks.exclusive(Key::Participant(self.session, self.participant))?;
        let channel = match self.coming_in {
            ComingIn::Added(into) => into.map(|(channel, _)| channel),
            ComingIn::Joining(into) => into,
        };
        if let Some(channel) = channel {
            locks.shared(Key::Channel(self.session, channel))?;
        }
        Ok(())
    }

    /// Who adds is asked first whether they may change the session (`UpdateSession`) - unless the
    /// one taken in is in it already and a channel is named - and then the channel
    /// (`UpdateChannel`, issues 46, 198, 221), before anything of the one taken in is looked at;
    /// who joins is asked by `take_in`, as their own act, the channel reached as joining reaches
    /// it: not asked whether they may read it - joining it decides. The session running or not:
    /// one that does not run is not started (issue 659).
    ///
    /// # Errors
    /// `StoreError::PermissionDenied` if whoever adds may not change the session or the channel;
    /// as `SessionAt::channel_for`; as `take_in`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, participant, coming_in, .. } = self;
        let access = kernel.access_policy();
        let reaching = coming_in.reaching();
        let (entry, into) = match coming_in {
            ComingIn::Added(into) => {
                let document = session.controller().load();
                if into.is_none() || !document.takes_part(participant) {
                    let changing = ActionType::update(Session::KIND, &document.security_attributes);
                    access.require(&context, changing, StoreError::PermissionDenied).await?;
                }
                let channel = match into {
                    Some((id, history)) => {
                        let channel = session.channel_for(kernel, &context, id, reaching).await?;
                        let attributes = channel.controller().load().security_attributes.clone();
                        let changing = ActionType::update(Channel::KIND, &attributes);
                        access.require(&context, changing, StoreError::PermissionDenied).await?;
                        Some((channel, history))
                    }
                    None => None,
                };
                (Entry::Added, channel)
            }
            ComingIn::Joining(into) => {
                let channel = match into {
                    Some(id) => {
                        let channel = session.channel_for(kernel, &context, id, reaching).await?;
                        Some((channel, HistoryAccess::All))
                    }
                    None => None,
                };
                (Entry::Joining, channel)
            }
        };
        let line = into.as_ref().map(|(channel, history)| {
            (channel, *history, ThreadId::line(channel.controller().id()))
        });
        take_in_at(log, kernel, &session, &context, locks, participant, entry, line).await
    }
}

impl ComingIn {
    /// How whoever takes them in reaches the session and the channel, as the way they come in
    /// reaches them (`Entry::reaching`).
    fn reaching(&self) -> Reaching {
        let entry = match self {
            ComingIn::Added(_) => Entry::Added,
            ComingIn::Joining(_) => Entry::Joining,
        };
        entry.reaching()
    }
}

/// Lets a participant go from a session with every channel of it, or from one channel - removed by
/// whoever may change them, or leaving by their own act -, the session running or not: one that
/// does not run is not started (issue 659).
pub struct LetGo {
    context: SecurityContext,
    session: SessionId,
    participant: ActorId,
    from: Option<ChannelId>,
    exit: Exit,
}

/// How someone goes out of a session or a channel: the one way out, asked for in two ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// Removed by whoever may change the session, or the channel (`UpdateSession`,
    /// `UpdateChannel`).
    Removed,
    /// By their own act, themselves or their own agent (`LeaveSession`, `LeaveChannel`, issues
    /// 562, 590).
    Leaving,
}

impl Exit {
    /// How `participant` goes out when `context` removes them: by their own act where `context`
    /// acts for them (`principal_id`), as `LetGo::leaving` takes out whom it acts for - who removes
    /// themselves leaves, asked as leaving (issue 679), since letting them go from the group of
    /// participants first would leave them nothing they reach the session or channel by where only
    /// the group lets them change it; from a thread, which no group follows, so that removing
    /// oneself is asked one way everywhere -; removed by whoever may change it otherwise.
    pub(crate) fn removing(context: &SecurityContext, participant: ActorId) -> Self {
        if context.principal_id == participant {
            Exit::Leaving
        } else {
            Exit::Removed
        }
    }

    /// In whose name the one who goes out is stored, on behalf of `context`: whoever removes them;
    /// the kernel's for one who leaves, once that was permitted.
    fn storing(self, context: &SecurityContext) -> SecurityContext {
        match self {
            Exit::Removed => context.clone(),
            Exit::Leaving => SecurityContext::system(),
        }
    }
}

impl LetGo {
    /// Lets `participant` go on behalf of `context`, who may change the session - from it and every
    /// channel of it (`let_go_from_session`) -, or with `from` the channel - from it alone
    /// (`let_go_from_channel`); one who removes themselves leaves (`Exit::removing`).
    pub fn removed(
        context: &SecurityContext,
        session: SessionId,
        participant: ActorId,
        from: Option<ChannelId>,
    ) -> Self {
        let exit = Exit::removing(context, participant);
        Self { context: context.clone(), session, participant, from, exit }
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - out by their own act:
    /// out of the session and every channel of it (`let_go_from_session`), or with `from` out of
    /// that channel alone (`let_go_from_channel`).
    pub fn leaving(
        context: &SecurityContext,
        session: SessionId,
        participant: ActorId,
        from: Option<ChannelId>,
    ) -> Self {
        Self { context: context.clone(), session, participant, from, exit: Exit::Leaving }
    }
}

procedure_in_session!(LetGo);

#[async_trait]
impl InSession for LetGo {
    type Plan = ();
    type Output = ();

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    /// A session that does not run is locked exclusively, its channels with it; one that runs as
    /// letting go needs it (`lock_letting_go`).
    async fn enumerate(
        &self,
        _: &Kernel,
        running: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        lock_letting_go(locks, running, self.session, self.participant, self.from).await
    }

    /// # Errors
    /// As `SessionAt::channel_for` for the channel named, and as `let_go_from_channel` or
    /// `let_go_from_session`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, participant, from, exit, .. } = self;
        match from {
            Some(channel) => {
                let channel =
                    session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
                let_go_from_channel(kernel, &channel, &context, participant, exit).await
            }
            None => let_go_from_session(kernel, &session, &context, participant, exit).await,
        }
    }
}

/// Takes a participant of a channel into a further thread of it (issue 602) - added by whoever may
/// change the channel, or joining by their own act -, the session running or not: one that does
/// not run is not started (issue 659).
pub struct TakeIntoThread {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
    thread: ThreadId,
    participant: ActorId,
    entry: ThreadEntry,
}

impl TakeIntoThread {
    /// Takes `participant` into `thread` of `channel` of `session` on behalf of `context`, who may
    /// change the channel (`take_into_thread`).
    pub fn added(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Self {
        let context = context.clone();
        Self { context, session, channel, thread, participant, entry: ThreadEntry::Added }
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - into `thread` of
    /// `channel` of `session` by their own act (`take_into_thread`).
    pub fn joining(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Self {
        let context = context.clone();
        Self { context, session, channel, thread, participant, entry: ThreadEntry::Joining }
    }
}

procedure_in_session!(TakeIntoThread);

#[async_trait]
impl InSession for TakeIntoThread {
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
        lock_thread_change(locks, self.session, self.channel, self.thread, self.participant)
    }

    /// The session running or not: one that does not run is not started (issue 659).
    ///
    /// # Errors
    /// As `SessionAt::channel_for`, `require_thread_entry` and `take_into_thread`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, channel, thread, participant, entry, .. } = self;
        let channel = session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
        let document = channel.controller().load();
        let resolved =
            require_thread_entry(kernel, &document, &context, participant, entry).await?;
        take_into_thread(log, kernel, &channel, &context, resolved, thread).await
    }
}

/// Lets a participant of a channel go from one thread of it alone (issue 602) - removed by whoever
/// may change the channel, or leaving by their own act -, staying in its other threads; the session
/// running or not, one that does not run not started (issue 659).
pub struct LetGoFromThread {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
    thread: ThreadId,
    participant: ActorId,
    exit: Exit,
}

impl LetGoFromThread {
    /// Lets `participant` go from `thread` of `channel` of `session` on behalf of `context`, who
    /// may change the channel (`let_go_from_thread`); one who removes themselves leaves
    /// (`Exit::removing`).
    pub fn removed(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Self {
        let exit = Exit::removing(context, participant);
        let context = context.clone();
        Self { context, session, channel, thread, participant, exit }
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - out of `thread` of
    /// `channel` of `session` by their own act (`let_go_from_thread`).
    pub fn leaving(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Self {
        let context = context.clone();
        Self { context, session, channel, thread, participant, exit: Exit::Leaving }
    }
}

procedure_in_session!(LetGoFromThread);

#[async_trait]
impl InSession for LetGoFromThread {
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
        lock_thread_change(locks, self.session, self.channel, self.thread, self.participant)
    }

    /// # Errors
    /// As `SessionAt::channel_for` and `let_go_from_thread`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, channel, thread, participant, exit, .. } = self;
        let channel = session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
        let_go_from_thread(kernel, &channel, &context, participant, thread, exit).await
    }
}

/// Locks what taking `participant` into `thread` of `channel` of `session`, or letting them go from
/// it, needs (issue 602): the participant exclusively, so that nobody takes them in or lets them go
/// meanwhile; the channel and the thread shared, so that nobody closes the thread before they have
/// joined or left it.
///
/// # Errors
/// A `Conflict` if anything of it is held otherwise.
fn lock_thread_change(
    locks: &mut Locks<'_>,
    session: SessionId,
    channel: ChannelId,
    thread: ThreadId,
    participant: ActorId,
) -> Result<(), Conflict> {
    locks.exclusive(Key::Participant(session, participant))?;
    locks.shared(Key::Channel(session, channel))?;
    locks.shared(Key::Thread(session, channel, thread))
}

/// How someone comes into a session and its channels: the one way in, asked for in four ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Added by whoever may change the session, or the channel (`UpdateSession`, `UpdateChannel`).
    Added,
    /// By their own act, where the session or the channel lets them join (`JOIN`).
    Joining,
    /// As a founder of a channel just created (issue 420), named by whoever created it: creating
    /// it (`CreateChannel`) was what was asked.
    Founding,
    /// As a founder of a thread just opened (issue 557), named by whoever opened it: opening it
    /// (`OpenThreadChannel`) was what was asked, and the founder is whom they act for, or an agent
    /// of their own.
    FoundingThread,
}

impl Entry {
    /// How whoever takes them in reaches the session and the channel: who adds by reading them,
    /// who joins or founds as joining reaches them.
    fn reaching(self) -> Reaching {
        match self {
            Entry::Added => Reaching::Reading,
            Entry::Joining | Entry::Founding | Entry::FoundingThread => Reaching::Joining,
        }
    }

    /// Whether it founds a channel or a thread: given what is said from its join on.
    fn founds(self) -> bool {
        matches!(self, Entry::Founding | Entry::FoundingThread)
    }

    /// In whose name the one who comes in is stored, on behalf of `context`: whoever adds them;
    /// the kernel's for one who joins or founds, once that was permitted.
    fn storing(self, context: &SecurityContext) -> SecurityContext {
        match self {
            Entry::Added => context.clone(),
            Entry::Joining | Entry::Founding | Entry::FoundingThread => SecurityContext::system(),
        }
    }
}

/// Takes `participant` into `session` on behalf of `context` - unless in it already - and, with
/// `into`, into its channel of that id, seeing as much of its history as granted, taking part in
/// that thread, by the way `entry` says; what that way asks of whoever takes them in is asked
/// before. The channel is reached as `entry` reaches it (`Entry::reaching`); `locks` give the
/// proofs of what the steps change.
///
/// # Errors
/// `SessionError::ChannelNotFound` for a channel the session does not list, or one `context` may
/// not read where it is added; `ChannelUnavailable` for one that does not run in a session that
/// runs; as `take_in_at`.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
pub async fn take_in(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    locks: &Locks<'_>,
    participant: ActorId,
    entry: Entry,
    into: Option<(ChannelId, HistoryAccess, ThreadId)>,
) -> Result<(), SessionError> {
    let Some((channel, access, thread)) = into else {
        return take_in_at(log, kernel, session, context, locks, participant, entry, None).await;
    };
    let channel = session.channel_for(kernel, context, channel, entry.reaching()).await?;
    let into = Some((&channel, access, thread));
    take_in_at(log, kernel, session, context, locks, participant, entry, into).await
}

/// Takes `participant` in as `take_in` does, into `channel` of `into` reached already: first into
/// the session (`take_into_session`), then into the channel (`take_into_channel`).
///
/// # Errors
/// As `take_into_session` and `take_into_channel`.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
pub(crate) async fn take_in_at(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    locks: &Locks<'_>,
    participant: ActorId,
    entry: Entry,
    into: Option<(&ChannelAt, HistoryAccess, ThreadId)>,
) -> Result<(), SessionError> {
    let channel = into.map(|(channel, ..)| channel);
    let resolved =
        take_into_session(log, kernel, session, context, participant, entry, channel).await?;
    let Some(line) = into else { return Ok(()) };
    take_into_channel(log, kernel, session, context, locks, resolved, entry, line).await
}

/// The first part of taking `participant` in (`take_in`): everything is asked of them once, in
/// this order - whose participant they are, the session first (`newcomer`), then `channel`
/// (`require_entry`), then anything in their name: whether they can run and may take part in
/// `channel` (`Participation::require_admitted`, issue 562) -, and they are listed in `session`
/// unless in it already, stored in the name the way `entry` says and announced by the session's
/// controller, the listing taken back by `log` if a later step fails - the session as it was,
/// their invitation given back (issue 590). Answers them resolved, to be taken into `channel`
/// with (`take_into_channel`). For `thread::open` on its own as well, which asks every founder
/// before the thread is there.
///
/// # Errors
/// As `newcomer` and `require_entry`; `ChannelError::OutOfScope` or `NotCleared`,
/// `StoreError::PermissionDenied` for an agent that cannot run; `SessionError::CannotTakeIn` for
/// an internal actor; what storing the session reports.
pub(crate) async fn take_into_session(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    participant: ActorId,
    entry: Entry,
    channel: Option<&ChannelAt>,
) -> Result<ResolvedParticipant, SessionError> {
    let document = session.controller().load();
    let classified = channel.map(|channel| channel.controller().load());
    let classified = classified.as_deref();
    let resolved = newcomer(kernel, session, context, participant, classified, entry).await?;
    match classified {
        Some(channel) => require_entry(kernel, channel, context, &resolved, entry).await?,
        // Without a channel there is no thread, and nobody is taken in as its founder.
        None if entry == Entry::FoundingThread => {
            return Err(anyhow::anyhow!("{participant} founds a thread of no channel").into());
        }
        None => {}
    }
    let admitting = slice::from_ref(&resolved);
    kernel.participation().require_admitted(context, classified, admitting).await?;
    if !document.takes_part(participant) {
        let listed = Participant::of(participant).ok_or(SessionError::CannotTakeIn(participant))?;
        let controller = Arc::clone(session.controller());
        let before = controller.add_participant(&entry.storing(context), listed).await?;
        info!(
            session = %document.id,
            participant = %participant,
            by = %context.caller_id,
            "Taken into the session"
        );
        log.record("taking someone into a session", async move {
            Ok(controller.roll_back_participant_addition(participant, &before).await?)
        });
    }
    Ok(resolved)
}

/// `actor`, to be taken into `session` - and into `channel` if one is named - on behalf of
/// `context` by the way `entry` says, read and resolved, once what the session asks of them is
/// asked: that they are not in it already, unless a channel is named; by their own act, where
/// joining, whether its access list lets them join (`JOIN`), unless they are in it. Asked before
/// the channel (`require_entry`) and anything in their name: whose participant it is first (issue
/// 562). Whoever takes them in reads them first, a user to find out that they exist (issue 120) -
/// but a founder of a channel just created, whom the session lists -, and a running session
/// follows one not in it from then on (`SessionLoop::follow`); one that does not run follows its
/// participants as it starts. Stores nothing.
///
/// # Errors
/// `SessionError::AlreadyParticipant`, `CannotTakeIn` - also for a user or agent that no longer
/// exists; `ChannelError::NotInSession` for a founder of a channel the session does not list;
/// `StoreError::PermissionDenied` if they may not join; whatever reading them reports.
async fn newcomer(
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    actor: ActorId,
    channel: Option<&Channel>,
    entry: Entry,
) -> Result<ResolvedParticipant> {
    let document = session.controller().load();
    let listed = document.participants.iter().find(|p| p.actor_id() == actor).cloned();
    if listed.is_some() && channel.is_none() {
        let id = document.id;
        return Err(SessionError::AlreadyParticipant { session: id, participant: actor }.into());
    }
    let in_session = listed.is_some();
    let participant = match (entry, listed) {
        // A founder of a channel just created is one of the session's, named by its creator:
        // creating the channel with them was what was asked (issue 420).
        (Entry::Founding, Some(listed)) => listed,
        (Entry::Founding, None) => {
            let channel = channel.ok_or_else(|| anyhow::anyhow!("{actor} founds no channel"))?;
            let outside = ChannelError::NotInSession { participant: actor, channel: channel.id };
            return Err(outside.into());
        }
        _ => {
            let participant = Participant::of(actor).ok_or(SessionError::CannotTakeIn(actor))?;
            let stores = kernel.entity_stores();
            match participant {
                Participant::User(id) => drop(stores.users.get(context, id).await?),
                Participant::Agent(id) => drop(stores.agents.get(context, id).await?),
            }
            participant
        }
    };
    // Followed before it is resolved, so that nothing of it is missed until it is listed - its
    // deletion above all, which its actor follows once it is taken in (`Follow`). One refused, or
    // taken out of the session again by the compensation of taking it in, is followed for nothing,
    // which is harmless: its channels look only at whom they list. A session that does not run
    // follows nobody: its channels follow their agents as it starts (issue 659).
    if let (false, SessionAt::Running(running)) = (in_session, session) {
        running.follow(&participant);
    }
    let channel_id = channel.map(|channel| channel.id);
    let resolving = kernel.actor_directory().resolve(&participant, document.id, channel_id);
    let resolved = resolving.await?.ok_or(SessionError::CannotTakeIn(actor))?;
    if !in_session && entry == Entry::Joining {
        let joining = ActionType::custom(Session::KIND, &JOIN, &document.security_attributes);
        let refusal = StoreError::PermissionDenied;
        kernel.participation().require_own_act(&resolved, context, joining, refusal).await?;
    }
    Ok(resolved)
}

/// Nothing if the one to take in, `resolved`, comes into `channel` by the way `entry` says as the
/// channel lets them, asked in `context`, whoever takes them in: by their own act, where joining,
/// whether the channel's access list lets them join (`JOIN`); where founding a thread of it,
/// whether they are whom `context` acts for or an agent of their own (issue 557), opening the
/// thread being permitted. Nothing for one added or founding the channel: changing the channel
/// was asked before (`TakeIn`), or creating it. Whose participant it is, asked after the session
/// asked its own (`newcomer`) and before anything in their name (issue 562) - refused as the
/// session refuses joining it, since taking in goes through the session.
///
/// # Errors
/// `StoreError::PermissionDenied` if they may not.
async fn require_entry(
    kernel: &Kernel,
    channel: &Channel,
    context: &SecurityContext,
    resolved: &ResolvedParticipant,
    entry: Entry,
) -> Result<()> {
    let attributes = &channel.security_attributes;
    let participation = kernel.participation();
    let refusal = StoreError::PermissionDenied;
    match entry {
        Entry::Joining => {
            let joining = ActionType::custom(Channel::KIND, &JOIN, attributes);
            participation.require_own_act(resolved, context, joining, refusal).await?;
        }
        Entry::FoundingThread => {
            let founding = ActionType::custom(Channel::KIND, &OPEN_THREAD, attributes);
            participation.require_own(resolved, context, founding, refusal)?;
        }
        Entry::Added | Entry::Founding => {}
    }
    Ok(())
}

/// The second part of taking someone in (`take_in`), once they were asked and are in `session`, as
/// `resolved`: listed in the channel of `line`, seeing as much of its history as granted
/// (`history_start`) - refused for one who takes part in it, or one the session does not list -,
/// stored in the name the way `entry` says and announced by the channel's controller. In a running
/// channel, one listed whose actor does not run and whose membership goes on, left out as the
/// channel started, has it started again, recording nothing, by the proof `locks` give of the
/// participant (`start_again`); anyone else has their actor started to take part in its thread
/// (`ChannelLoop::add_actor`), and
/// waited for - a founder's too, so that the channel holds it once taken in, as `run` takes it in
/// (issue 659). In a channel that does not run, nobody is built: their join is recorded at once in
/// its history by its state, as `run` records it (`ChannelStateController::join`, issue 659), and
/// their actor starts with the
/// channel - left out then if it cannot run. Taken back by `log` if a later step fails: the channel
/// is again as it was, their invitation given back, and then the actor leaves, waited for, or their
/// leave is recorded - stored first, as letting someone go stores first (`let_go_out_of`), so that
/// whoever follows the participants by the leave the channel tells, the approver among them, reads
/// them gone (issue 603). An actor that cannot be started, or a join that cannot be recorded, takes
/// the channel back at once (`all_or_nothing`).
///
/// # Errors
/// As `history_start`, `ChannelLoop::add_actor` and `ChannelStateController::join`;
/// `ChannelError::AlreadyParticipant` or `NotInSession`; what storing the channel reports - a
/// `StoreError` if whoever stores it may not change it; `ChannelError::Stopped` if the channel
/// stopped before it started the actor; `SessionError::Failed`, its cause `Uncovered`, if one
/// started again is not held exclusively by `locks`.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
pub(crate) async fn take_into_channel(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    locks: &Locks<'_>,
    resolved: ResolvedParticipant,
    entry: Entry,
    (channel, history, thread): (&ChannelAt, HistoryAccess, ThreadId),
) -> Result<(), SessionError> {
    let participant = resolved.actor_id();
    let document = channel.controller().load();
    let id = document.id;
    let refusal = |error: ChannelError| SessionError::from(Error::from(error));
    let taking_part = match channel {
        ChannelAt::Running(running) => running.runs(participant),
        // Nobody runs in a channel that does not run: one it lists takes part in it.
        ChannelAt::Stopped(..) => document.lists(participant),
    };
    if taking_part {
        return Err(refusal(ChannelError::AlreadyParticipant { participant, channel: id }));
    }
    let in_session = session.controller().load();
    let listed = in_session.participants.iter().find(|p| p.actor_id() == participant).cloned();
    let Some(listed) = listed else {
        return Err(refusal(ChannelError::NotInSession { participant, channel: id }));
    };
    if let (ChannelAt::Running(running), true) = (channel, document.lists(participant)) {
        let memberships = channel.state().read(|s| s.attendance().memberships(participant)).await;
        if !memberships.is_empty() {
            let threads = memberships.into_keys().collect();
            let locked = locks.locked(Key::Participant(in_session.id, participant))?;
            return start_again(running, &locked, resolved, &threads).await;
        }
    }
    let from = match entry.founds() {
        true => None,
        false => history_start(kernel.history_store().as_ref(), id, history).await?,
    };
    let controller = channel.controller();
    // Listed, and the channel as it was stored again by `step` if their actor cannot start, or
    // their join cannot be recorded - the one step of taking them in, all or nothing -; once it is
    // done, by `log`, before the actor leaves or the leave is recorded (issue 603).
    let list = async |step: &mut CompensationLog| -> Result<Channel, SessionError> {
        let before = controller.add_participant(&entry.storing(context), listed).await?;
        let undo = taking_back(controller, participant, before.clone());
        step.record("listing someone in a channel", async move { Ok(undo.await?) });
        Ok(before)
    };
    match channel {
        ChannelAt::Running(running) => {
            let threads = BTreeSet::from([thread]);
            let taking = all_or_nothing("taking someone into a channel", async |step| {
                let before = list(step).await?;
                let started = running.add_actor(resolved, threads, from, Some(context)).await;
                Ok::<_, SessionError>((before, started?))
            });
            let (before, started) = taking.await?;
            let running = Arc::clone(running);
            let undo = taking_back(controller, participant, before);
            log.record("taking someone into a channel", async move {
                let undone = undo.await;
                running.remove_actor(participant, &SecurityContext::system()).await;
                Ok(undone?)
            });
            if !started.carried_out().await {
                return Err(refusal(ChannelError::Stopped { participant, channel: id }));
            }
        }
        ChannelAt::Stopped(_, state) => {
            // Recorded at once, as `run` records it as it starts their actor (issue 659); one let
            // go before whose leave was not recorded has it recorded first
            // (`ChannelStateController::join`).
            let directory = kernel.actor_directory();
            let name = directory.named(participant).await;
            let line = ThreadId::line(id);
            let announcing = directory.answering(&document, context, line).await;
            let threads = BTreeSet::from([thread]);
            let before = all_or_nothing("taking someone into a channel", async |step| {
                let before = list(step).await?;
                let joined = state.join(participant, name.clone(), &threads, from, &announcing);
                joined.await.stored?;
                Ok::<_, SessionError>(before)
            })
            .await?;
            let system = state.in_systems_name();
            let state = Arc::clone(state);
            let undo = taking_back(controller, participant, before);
            log.record("taking someone into a channel", async move {
                let undone = undo.await;
                let end = state.read(|state| state.history().end()).await;
                let left = state.leave(participant, name, end, &system).await.stored;
                // Both failing, the leave's error is answered; the document's is logged.
                if let (Err(undone), Err(_)) = (&undone, &left) {
                    warn!(
                        "Taking {} into channel {} cannot be undone: {}",
                        participant, id, undone
                    );
                }
                left?;
                Ok(undone?)
            });
        }
    }
    info!("{} joined channel {}", participant, id);
    Ok(())
}

/// Stores `channel`, which `participant` was added to, back as it was `before`, in the system's
/// name - as taking them in is taken back.
fn taking_back(
    channel: &Arc<ChannelController>,
    participant: ActorId,
    before: Channel,
) -> impl Future<Output = StoreResult<()>> + Send + 'static {
    let channel = Arc::clone(channel);
    async move { channel.roll_back_participant_addition(participant, &before).await }
}

/// Starts again the actor of `resolved`, a member of the running channel `channel` whose actor does
/// not run, left out as the channel started, held by `locked`, in `attending`, the threads of its
/// memberships, which go on: nothing is recorded, and what it sees of the history is what it was
/// granted as it joined - a grant asked now is not taken (`ChannelLoop::start_member`, issue
/// 659). Waited for until `run` started it. Nothing to take back if a later step fails: neither
/// document nor history changed, and the actor of a member runs as it should.
///
/// # Errors
/// As `ChannelLoop::start_member`; `ChannelError::Stopped` if the channel stopped before it
/// started the actor.
async fn start_again(
    channel: &ChannelLoop,
    locked: &Locked<'_>,
    resolved: ResolvedParticipant,
    attending: &BTreeSet<ThreadId>,
) -> Result<(), SessionError> {
    let participant = resolved.actor_id();
    let started = channel.start_member(locked, resolved, Some(attending)).await?;
    if !started.carried_out().await {
        let stopped = ChannelError::Stopped { participant, channel: channel.id() };
        return Err(Error::from(stopped).into());
    }
    info!("{} takes part in channel {} again", participant, channel.id());
    Ok(())
}

/// Lets `participant` go from `session` and every channel of it on behalf of `context`, by the way
/// `exit` says (issue 590), for a procedure that holds what letting them go needs
/// (`lock_letting_go`) - `LetGo`, or closing a thread with the agents it owns (`thread::Close`,
/// issue 598). Everything is asked first: of whoever removes them whether they may change the
/// session (`UpdateSession`), before anything of the one let go; then that they take part, and
/// whether they may leave by their own act (`require_exit_from_session`). Out of the session first,
/// so that nobody takes them into one of its channels from then on - nothing for one out of it
/// already, as a letting go that failed in a channel left them; then out of every channel of it in
/// the system's name, kept as removed by `context`'s caller, all at once (`let_go_out_of`) - a
/// running one until its actor ended, one that does not run, in a session that runs (issue 463) or
/// not (issue 659), in its document and its history, the copy a running session holds too, so that
/// it is built without them. A deleted channel lets them go as it is restored
/// (`session::procedure::channel::Restore`). Nothing is rolled back - taking them out of a channel
/// ended their turn -: a channel that fails leaves the error to the caller, and asking again, for
/// one out of the session and not yet out of each of its channels, finishes it. A channel of a
/// session that does not run is taken over here (`let_go_out_of_stopped`), also one its caller took
/// over already - closing a thread: taken over again, its stored state read once more, which
/// changes nothing.
///
/// # Errors
/// `StoreError::PermissionDenied` if whoever removes them may not change the session; as
/// `require_exit_from_session`; whatever storing the session or a channel reports.
pub(crate) async fn let_go_from_session(
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    participant: ActorId,
    exit: Exit,
) -> Result<(), SessionError> {
    let document = session.controller().load();
    if exit == Exit::Removed {
        let changing = ActionType::update(Session::KIND, &document.security_attributes);
        kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
    }
    let channels = session.channels(kernel).await?;
    require_exit_from_session(kernel, &document, &channels, context, participant, exit).await?;
    match session.controller().remove_participant(&exit.storing(context), participant).await {
        // Out of the session already - not the store's `NotFound` of the session itself.
        Ok(_) | Err(StoreError::NotFound { entity: "participant", .. }) => {}
        Err(error) => return Err(error.into()),
    }
    // Letting them go from the session was permitted; storing in its channels is the kernel's.
    let system = SecurityContext::system();
    let mut letting_go = Vec::new();
    match session {
        SessionAt::Running(running) => {
            for channel in document.channels.clone() {
                match running.listed_channel(channel) {
                    Some((_, ChannelRun::Running(channel_loop))) => {
                        letting_go.push(ChannelAt::Running(channel_loop));
                    }
                    // Not while it is built again: the procedure holds the channel, which
                    // building it again holds too (`session::procedure::channel::Start`).
                    Some((held, ChannelRun::Unavailable(cause))) if held.lists(participant) => {
                        let held = Channel::clone(&held);
                        let controller = kernel.session_manager().channel_controller(held).await;
                        let_go_out_of_stopped(kernel, &controller, context, &system, participant)
                            .await?;
                        running.hold_unavailable(Channel::clone(&controller.load()), cause);
                    }
                    Some(_) | None => {}
                }
            }
        }
        SessionAt::Stopped(_) => {
            // Each tried, as the channels of a running session are, whatever another answers.
            let mut stopped = Vec::new();
            for channel in channels.into_iter().filter(|channel| channel.lists(participant)) {
                let channel = Channel::clone(&channel);
                stopped.push(kernel.session_manager().channel_controller(channel).await);
            }
            let letting_go = stopped.iter().map(|controller| {
                let_go_out_of_stopped(kernel, controller, context, &system, participant)
            });
            future::join_all(letting_go).await.into_iter().collect::<Result<Vec<()>, _>>()?;
        }
    }
    let letting_go =
        letting_go.iter().map(|c| let_go_out_of(kernel, c, context, &system, participant));
    future::join_all(letting_go).await.into_iter().collect::<Result<Vec<()>, _>>()?;
    let id = document.id;
    info!(
        session = %id,
        participant = %participant,
        by = %context.caller_id,
        "Let go from the session"
    );
    Ok(())
}

/// Nothing if `participant` may go out of `session` on behalf of `context` by the way `exit` says
/// (`let_go_from_session`), which asked whoever removes them whether they may change the session
/// before: they take part in it, or in a channel of it - one let go from the session whom a channel
/// failed to let go -; by their own act, whether leaving (`LeaveSession`) is permitted in the
/// participant's own context, an agent's by its owner, as leaving a channel is
/// (`require_exit_from_channel`). One that cannot be resolved, a deleted agent, cannot leave:
/// whoever may change the session lets it go.
///
/// # Errors
/// `SessionError::NotAParticipant`; `StoreError::PermissionDenied` if they may not leave; what
/// resolving the participant reports (`ActorDirectory::resolve`).
async fn require_exit_from_session(
    kernel: &Kernel,
    document: &Session,
    channels: &[Arc<Channel>],
    context: &SecurityContext,
    participant: ActorId,
    exit: Exit,
) -> Result<()> {
    let listed = |participants: &[Participant]| {
        participants.iter().find(|p| p.actor_id() == participant).cloned()
    };
    let found = listed(&document.participants)
        .or_else(|| channels.iter().find_map(|channel| listed(&channel.participants)));
    let Some(leaver) = found else {
        return Err(SessionError::NotAParticipant { session: document.id, participant }.into());
    };
    if exit == Exit::Leaving {
        let leaving = ActionType::LeaveSession(&document.security_attributes);
        let resolving = kernel.actor_directory().resolve(&leaver, document.id, None);
        let Some(resolved) = resolving.await? else {
            return Err(StoreError::PermissionDenied(leaving.refused()).into());
        };
        let refusal = StoreError::PermissionDenied;
        kernel.participation().require_own_leave(&resolved, context, leaving, refusal).await?;
    }
    Ok(())
}

/// Lets `participant` go from `channel` alone on behalf of `context`, by the way `exit` says
/// (issues 46, 562), for a procedure that holds what letting them go needs (`lock_letting_go`):
/// asked as the channel asks it (`require_exit_from_channel`), then taken out (`let_go_out_of`):
/// in a channel that runs until its actor ended, in one that does not their leave recorded at
/// once. Stored in the name the way says (`Exit::storing`) - whoever removes them asked as
/// `UpdateChannel` before, as the group of its participants lets them go before it is stored
/// (issue 679), and again as it is stored.
///
/// # Errors
/// As `require_exit_from_channel`; whatever storing the channel or its history reports.
pub(crate) async fn let_go_from_channel(
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    participant: ActorId,
    exit: Exit,
) -> Result<(), SessionError> {
    let document = channel.controller().load();
    require_exit_from_channel(kernel, &document, context, participant, exit).await?;
    let_go_out_of(kernel, channel, context, &exit.storing(context), participant).await
}

/// Nothing if `participant` may go out of `channel` on behalf of `context` by the way `exit` says
/// (`let_go_from_channel`): removed, whether whoever removes them may change the channel
/// (`UpdateChannel`), before anything of the one removed, as `let_go_from_session` asks; the
/// channel lists them; by their own act, whether leaving (`LeaveChannel`) is permitted in the
/// participant's own context, an agent's by its owner, as joining is (`require_entry`). Whether it
/// could run is not asked: an agent whose personality was withdrawn is taken out by its owner. One
/// that cannot be resolved, a deleted agent resting in the channel, cannot leave: whoever may
/// change the channel removes it.
///
/// # Errors
/// `StoreError::PermissionDenied` if whoever removes them may not change the channel;
/// `ChannelError::NotAParticipant`; `ChannelError::Forbidden` if they may not leave; what
/// resolving the participant reports (`ActorDirectory::resolve`).
async fn require_exit_from_channel(
    kernel: &Kernel,
    channel: &Channel,
    context: &SecurityContext,
    participant: ActorId,
    exit: Exit,
) -> Result<()> {
    if exit == Exit::Removed {
        let changing = ActionType::update(Channel::KIND, &channel.security_attributes);
        kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
    }
    let listed = listed_in(channel, participant)?;
    if exit == Exit::Leaving {
        let id = channel.id;
        let resolved = resolve_in(kernel, channel, &listed).await?;
        let leaving = ActionType::LeaveChannel(&channel.security_attributes);
        let refusal = |refused| ChannelError::Forbidden { action: "leaving", channel: id, refused };
        let Some(resolved) = resolved else {
            return Err(refusal(leaving.refused()).into());
        };
        kernel.participation().require_own_leave(&resolved, context, leaving, refusal).await?;
    }
    Ok(())
}

/// Takes `participant` out of `channel` on behalf of `context`, stored in the name of `storing`,
/// once letting them go was asked; nothing for one it does not list (any more). Stored first, kept
/// as a former participant removed by `context`'s caller - asked as `UpdateChannel` of `storing` -
/// and announced by the channel's controller on the event bus (issue 73); then, in a channel that
/// runs, what they take part in of what runs ended, until their actor ended
/// (`ChannelLoop::remove_actor`), and in one that does not, taken over, their leave recorded in its
/// history at once by its state (`ChannelStateController::leave`, issue 659). A participant
/// without an actor - a deleted agent resting in the channel, one that cannot run - is removed from
/// the document (issue 314), and restored it does not come back here.
///
/// # Errors
/// What storing the channel or its history reports - a `StoreError` if `storing` may not change
/// it.
pub(crate) async fn let_go_out_of(
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    storing: &SecurityContext,
    participant: ActorId,
) -> Result<(), SessionError> {
    if !remove_listed(channel.controller(), context, storing, participant).await? {
        return Ok(());
    }
    match channel {
        ChannelAt::Running(running) => running.remove_actor(participant, context).await,
        ChannelAt::Stopped(controller, state) => {
            let channel = controller.load();
            let directory = kernel.actor_directory();
            let name = directory.named(participant).await;
            let line = ThreadId::line(channel.id);
            let announcing = directory.answering(&channel, context, line).await;
            let end = state.read(|state| state.history().end()).await;
            state.leave(participant, name, end, &announcing).await.stored?;
        }
    }
    Ok(())
}

/// Takes `participant` out of the channel `controller` holds the document of, which does not run,
/// as `let_go_out_of` does, the channel taken over (`ChannelAt::stopped`) - but one whose history
/// cannot be read, out of whose document alone they are taken: its leave is recorded as it is
/// built again once it can be read (`ChannelStateController::reconcile_stored`, issue 659).
///
/// # Errors
/// As `let_go_out_of`; what else taking the channel over reports.
pub(crate) async fn let_go_out_of_stopped(
    kernel: &Kernel,
    controller: &Arc<ChannelController>,
    context: &SecurityContext,
    storing: &SecurityContext,
    participant: ActorId,
) -> Result<(), SessionError> {
    match ChannelAt::stopped(kernel, Arc::clone(controller)).await {
        Ok(stopped) => let_go_out_of(kernel, &stopped, context, storing, participant).await,
        Err(SessionError::ChannelUnavailable { cause, .. })
            if matches!(*cause, Unavailable::History(_)) =>
        {
            if remove_listed(controller, context, storing, participant).await? {
                warn!(
                    "The leave of {} from channel {} is recorded once its history can be read",
                    participant,
                    controller.id()
                );
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// Takes `participant` out of the document `controller` holds, stored in the name of `storing`,
/// kept as a former participant removed by `context`'s caller (issue 73): what letting them go
/// stores first. Whether it listed them.
///
/// # Errors
/// What storing the document reports - a `StoreError` if `storing` may not change it.
async fn remove_listed(
    controller: &Arc<ChannelController>,
    context: &SecurityContext,
    storing: &SecurityContext,
    participant: ActorId,
) -> Result<bool, SessionError> {
    if !controller.load().lists(participant) {
        return Ok(false);
    }
    controller.remove_participant(storing, participant, context.caller_id).await?;
    Ok(true)
}

/// How a participant of a channel comes into a further thread of it (issue 602): the one way in,
/// asked for in three ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThreadEntry {
    /// Added by whoever may change the channel (`UpdateChannel`).
    Added,
    /// By their own act, where they may read the channel (`GetChannel`).
    Joining,
    /// As a founder of a thread just opened, named by whoever opened it: opening it
    /// (`OpenThreadChannel`) was what was asked, and the founder is whom they act for, or an agent
    /// of their own.
    Founding,
}

/// Takes `participant`, who takes part in `channel`, into its thread `thread` as well on behalf of
/// `context` (issue 602), once taking them in was asked (`require_thread_entry`), as `resolved`,
/// for a procedure that holds them and the thread (`lock_thread_change`) - `TakeIntoThread`, or
/// `thread::open` for a founder who takes part in the channel already. In a running channel `run`
/// records their join and their actor, if one runs, follows (`ChannelLoop::take_into_thread`),
/// waited for until the join is announced; in one that does not run, their join is recorded at once
/// in its history (issue 659). Either way the channel's state refuses what their memberships do not
/// allow (`ChannelStateController::join_thread`). Taken back by `log` if a later step fails - let
/// go from the thread again, or their leave recorded, in the system's name. The channel's document
/// is not changed: it lists who takes part in the channel, not where.
///
/// # Errors
/// As `ChannelLoop::take_into_thread` and `ChannelStateController::join_thread`;
/// `ChannelError::Stopped` if the channel stopped before it announced the
/// join; what reading or storing the history of a channel that does not run reports.
pub(crate) async fn take_into_thread(
    log: &mut CompensationLog,
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    resolved: ResolvedParticipant,
    thread: ThreadId,
) -> Result<(), SessionError> {
    let participant = resolved.actor_id();
    let (controller, state) = match channel {
        ChannelAt::Running(running) => {
            let joined = running.take_into_thread(&resolved, thread, context).await?;
            {
                let running = Arc::clone(running);
                log.record("taking someone into a thread", async move {
                    let system = SecurityContext::system();
                    let leaving = running.let_go_from_thread(participant, thread, &system).await;
                    leaving?.carried_out().await;
                    Ok(())
                });
            }
            if !joined.carried_out().await {
                let stopped = ChannelError::Stopped { participant, channel: running.id() };
                return Err(Error::from(stopped).into());
            }
            info!("{} joined thread {} of channel {}", participant, thread, running.id());
            return Ok(());
        }
        ChannelAt::Stopped(controller, state) => (controller, Arc::clone(state)),
    };
    let channel = controller.load();
    let directory = kernel.actor_directory();
    let several = resolved.takes_part_in_several_threads(kernel.agent_kinds());
    let name = directory.named(participant).await;
    let line = ThreadId::line(channel.id);
    let announcing = directory.answering(&channel, context, line).await;
    let joined = state.join_thread(participant, name.clone(), thread, several, &announcing).await;
    joined.map_err(Error::from)?.stored?;
    let system = state.in_systems_name();
    log.record("taking someone into a thread", async move {
        let left = state.leave_thread(participant, name, thread, &system).await;
        Ok(left.map_err(Error::from)?.stored?)
    });
    info!("{} joined thread {} of channel {}", participant, thread, channel.id);
    Ok(())
}

/// `participant`, whom `channel` lists, resolved, if they may be taken into a thread of it on
/// behalf of `context` by the way `entry` says (`take_into_thread`), asked before anything is
/// stored: added, whether `context` may change the channel (`UpdateChannel`), before anything of
/// the participant is looked at; by their own act, whether they may read the channel (`GetChannel`)
/// in the participant's own context, an agent's by its owner, as joining is asked
/// (`require_entry`); founding a thread, whether they are whom `context` acts for or an agent of
/// their own, opening the thread being permitted (`OpenThreadChannel`).
///
/// # Errors
/// `ChannelError::NotAParticipant` for one the channel does not list, or that cannot be resolved -
/// a deleted agent resting in it; `StoreError::PermissionDenied` if they may not.
pub(crate) async fn require_thread_entry(
    kernel: &Kernel,
    channel: &Channel,
    context: &SecurityContext,
    participant: ActorId,
    entry: ThreadEntry,
) -> Result<ResolvedParticipant> {
    let attributes = &channel.security_attributes;
    let refusal = StoreError::PermissionDenied;
    if entry == ThreadEntry::Added {
        let changing = ActionType::update(Channel::KIND, attributes);
        kernel.access_policy().require(context, changing, refusal).await?;
    }
    let not_taking_part = || ChannelError::NotAParticipant { participant, channel: channel.id };
    let resolved = resolve_in(kernel, channel, &listed_in(channel, participant)?).await?;
    let resolved = resolved.ok_or_else(not_taking_part)?;
    let participation = kernel.participation();
    match entry {
        ThreadEntry::Added => {}
        ThreadEntry::Joining => {
            let reading = ActionType::get(Channel::KIND, attributes);
            participation.require_own_act(&resolved, context, reading, refusal).await?;
        }
        ThreadEntry::Founding => {
            let founding = ActionType::custom(Channel::KIND, &OPEN_THREAD, attributes);
            participation.require_own(&resolved, context, founding, refusal)?;
        }
    }
    Ok(resolved)
}

/// `participant` as `channel` lists them: who is asked whether they may come into a thread of it,
/// or go out of it or of the channel.
///
/// # Errors
/// `ChannelError::NotAParticipant` for one the channel does not list.
fn listed_in(channel: &Channel, participant: ActorId) -> Result<Participant> {
    let listed = channel.participants.iter().find(|p| p.actor_id() == participant).cloned();
    listed.ok_or_else(|| ChannelError::NotAParticipant { participant, channel: channel.id }.into())
}

/// `listed`, a participant of `channel`, resolved (`ActorDirectory::resolve`); `None` for one
/// that cannot be resolved: a deleted user, or a deleted agent resting in the channel.
///
/// # Errors
/// What resolving them reports.
async fn resolve_in(
    kernel: &Kernel,
    channel: &Channel,
    listed: &Participant,
) -> Result<Option<ResolvedParticipant>> {
    kernel.actor_directory().resolve(listed, channel.session_id, Some(channel.id)).await
}

/// Lets `participant` go from `thread` of `channel` alone on behalf of `context`, by the way `exit`
/// says (issue 602), for a procedure that holds them and the thread (`lock_thread_change`): asked
/// as leaving the channel is asked (`require_exit_from_channel`) - whoever removes them, whether
/// they may change the channel (`UpdateChannel`) -, then, in a channel that runs, their leave
/// recorded by `run` and their actor, if one runs, following - its turn there ended
/// (`ChannelLoop::let_go_from_thread`) -, waited for until the leave is announced; in one that does
/// not, their leave recorded at once by its state (`ChannelStateController::leave_thread`). Nothing
/// is rolled back.
///
/// # Errors
/// As `require_exit_from_channel`, `ChannelLoop::let_go_from_thread` and
/// `ChannelStateController::leave_thread`; `ChannelError::Stopped` if the channel stopped before it
/// announced the leave.
pub(crate) async fn let_go_from_thread(
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    participant: ActorId,
    thread: ThreadId,
    exit: Exit,
) -> Result<(), SessionError> {
    let document = channel.controller().load();
    require_exit_from_channel(kernel, &document, context, participant, exit).await?;
    match channel {
        ChannelAt::Running(running) => {
            let left = running.let_go_from_thread(participant, thread, context).await?;
            if !left.carried_out().await {
                let stopped = ChannelError::Stopped { participant, channel: document.id };
                return Err(Error::from(stopped).into());
            }
        }
        ChannelAt::Stopped(_, state) => {
            let directory = kernel.actor_directory();
            let name = directory.named(participant).await;
            let line = ThreadId::line(document.id);
            let announcing = directory.answering(&document, context, line).await;
            let left = state.leave_thread(participant, name, thread, &announcing).await;
            left.map_err(Error::from)?.stored?;
        }
    }
    info!("{} left thread {} of channel {}", participant, thread, document.id);
    Ok(())
}

/// Locks what letting `participant` go from `session` needs, `running` where it runs: the
/// participant exclusively; the channel `from`, or every channel of the session - also one that
/// does not run, whose document letting go changes, and one that lists them only once they were
/// founded into it meanwhile - shared; and in each the threads they take part in shared, until they
/// have left them, so that nobody closes one before (`thread::Close`). What `LetGo` locks, and
/// `thread::Close` for each agent the thread owns (issue 598).
/// Asks nothing; of a session that does not run, the participant and the channel named alone.
///
/// # Errors
/// A `Conflict` if anything of it is held otherwise.
pub(crate) async fn lock_letting_go(
    locks: &mut Locks<'_>,
    running: Option<&SessionLoop>,
    session: SessionId,
    participant: ActorId,
    from: Option<ChannelId>,
) -> Result<(), Conflict> {
    locks.exclusive(Key::Participant(session, participant))?;
    let channels = match (from, running) {
        (Some(channel), _) => vec![channel],
        (None, Some(running)) => running.session().channels.clone(),
        (None, None) => Vec::new(),
    };
    for channel in channels {
        locks.shared(Key::Channel(session, channel))?;
        let Some(running) = running.and_then(|running| running.channel(channel)) else {
            continue;
        };
        for thread in running.threads_taken_part_in(participant).await {
            locks.shared(Key::Thread(session, channel, thread))?;
        }
    }
    Ok(())
}

/// Has the running channels follow whether an agent exists (issue 314): a deleted agent rests in
/// them, its actor stopped; a restored one runs again (`SessionLoop::follow_agents`). Holds
/// the agents it follows in each running session (`Key::Participant`) - an agent in every one, so
/// that whoever takes it in meanwhile is followed after - and the sessions' channels shared.
pub struct Follow {
    followed: Followed,
}

/// What a `Follow` follows.
enum Followed {
    /// One agent, in every running session.
    Agent(AgentId),
    /// Every agent of one running session.
    Session(SessionId),
}

impl Follow {
    /// Agent `agent` in every running session whose channels list it.
    pub fn agent(agent: AgentId) -> Self {
        Self { followed: Followed::Agent(agent) }
    }

    /// Every agent of running session `session`, after its follower lost events.
    pub fn session(session: SessionId) -> Self {
        Self { followed: Followed::Session(session) }
    }
}

#[async_trait]
impl Procedure for Follow {
    /// The sessions it follows agents in, each with the agents it holds there.
    type Plan = Vec<(SessionId, HashSet<AgentId>)>;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        let sessions = kernel.session_register();
        let ids = match self.followed {
            Followed::Session(session) => vec![session],
            Followed::Agent(_) => sessions.running_ids(),
        };
        let mut followed = Vec::new();
        for id in ids {
            let Some(running) = sessions.running(id) else { continue };
            let agents: HashSet<AgentId> = match self.followed {
                Followed::Agent(agent) => HashSet::from([agent]),
                Followed::Session(_) => running
                    .listed_channels()
                    .iter()
                    .flat_map(|(channel, _)| channel.participants.iter())
                    .filter_map(|participant| match participant {
                        Participant::Agent(agent) => Some(*agent),
                        Participant::User(_) => None,
                    })
                    .collect(),
            };
            for agent in &agents {
                locks.exclusive(Key::Participant(id, ActorId::Agent(*agent)))?;
            }
            for channel in &running.session().channels {
                locks.shared(Key::Channel(id, *channel))?;
                // The threads each takes part in: a deleted agent's actor leaves them (`LetGo`).
                let Some(channel_loop) = running.channel(*channel) else { continue };
                for agent in &agents {
                    let participant = ActorId::Agent(*agent);
                    for thread in channel_loop.threads_taken_part_in(participant).await {
                        locks.shared(Key::Thread(id, *channel, thread))?;
                    }
                }
            }
            followed.push((id, agents));
        }
        Ok(followed)
    }

    /// Nothing fails: what cannot be read or run is logged and left as it is.
    async fn carry_out(
        self,
        followed: Self::Plan,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let sessions = kernel.session_register();
        for (id, agents) in followed {
            if let Some(running) = sessions.running(id) {
                running.follow_agents(Some(&agents)).await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Follow, LetGo, LetGoFromThread, TakeIn, TakeIntoThread};
    use crate::component::BUNDLE_REF_KIND;
    use crate::kernel::Kernel;
    use crate::lock::testing::{waits_for, Held};
    use crate::session::channel::{ChannelError, ChannelLoop, ThreadSpec};
    use crate::session::procedure::channel::Start;
    use crate::session::procedure::follower::SessionFollower;
    use crate::session::testing::*;
    use crate::session::view::Viewer;
    use crate::session::ChannelSpec;
    use crate::session::{SessionError, SessionLoop};
    use crate::testing::{attributes, Script, ScriptedAgents, TestKernel, World};
    use anyhow::Error;
    use caelumora_domain::actor::{ActorEvent, ActorId};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::{Channel, ChannelId, HistoryAccess, Participant, ThreadId};
    use caelumora_domain::component::testing::{make_bundle, make_components};
    use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
    use caelumora_domain::event::{Announcing, GlobalEvent};
    use caelumora_domain::group::{Group, GroupId};
    use caelumora_domain::history::Reader;
    use caelumora_domain::lock::Key;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{AclEntry, SecurityAttributes};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::{Session, SessionUpdateEvent};
    use caelumora_domain::store::StoreError;
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{User, UserId};
    use caelumora_events::bus::SubscriptionTopic;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::SecurityContext;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::testing::record_users;
    use caelumora_store::testing::stored_agent;
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// Taking someone in and letting them go hold the participant exclusively, and the channel
    /// they are taken into or let go from shared - each waits for whoever holds either, and two
    /// changes of one participant do not cross.
    #[tokio::test]
    async fn taking_in_and_letting_go_hold_the_participant_and_its_channel() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let (id, channel) = (session.id(), session.channels()[0].id());
        let bob = ActorId::User(world.bob);

        let held = Held::key(&executor, Key::Participant(id, bob), true).await;
        let into = Some((channel, HistoryAccess::All));
        let adding = TakeIn::added(&alice, id, bob, into);
        waits_for(held, &executor, adding).await.expect("taken in once it is let go");

        let held = Held::key(&executor, Key::Channel(id, channel), true).await;
        let removing = LetGo::removed(&alice, id, bob, Some(channel));
        waits_for(held, &executor, removing).await.expect("let go once it is let go");

        let held = Held::key(&executor, Key::Channel(id, channel), true).await;
        let adding = TakeIn::added(&alice, id, bob, into);
        waits_for(held, &executor, adding).await.expect("taken in again once it is let go");

        let held = Held::key(&executor, Key::Participant(id, bob), true).await;
        let removing = LetGo::removed(&alice, id, bob, None);
        waits_for(held, &executor, removing).await.expect("let go from the session as well");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Taking someone into a running session holds it shared, as opening it does; one that does
    /// not run it holds exclusively, and does not start it (issue 659).
    #[tokio::test]
    async fn taking_in_holds_a_running_session_shared_and_one_that_does_not_run_exclusively() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let id = world.session_of(&[], &[], &[]).await.id();

        let held = Held::key(&executor, Key::Session(id), false).await;
        let adding = TakeIn::added(&alice, id, ActorId::User(world.bob), None);
        executor.run(adding).await.expect("taken in beside it");
        held.release().await;

        world.kernel.stop_session(&alice, id).await.unwrap();
        let held = Held::key(&executor, Key::Session(id), false).await;
        let adding = TakeIn::added(&alice, id, ActorId::User(world.carol), None);
        waits_for(held, &executor, adding).await.expect("taken in once it is let go");
        assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "and not started");
    }

    /// Following an agent holds its part in every running session - also one that does not list
    /// it yet, so that whoever takes it in meanwhile is followed after -; following a session after
    /// lost events holds every agent of it.
    #[tokio::test]
    async fn following_holds_the_agent_in_every_running_session() {
        let world =
            World::with(Vec::new(), vec![Arc::new(ScriptedAgents(Script::Hangs))], |_| Ok(()))
                .await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let with = world.shared_session(&[helper], &[]).await.id();
        let without = world.shared_session(&[], &[]).await.id();
        let agent = ActorId::Agent(helper);

        let held = Held::key(&executor, Key::Participant(with, agent), true).await;
        waits_for(held, &executor, Follow::agent(helper)).await.unwrap();

        let held = Held::key(&executor, Key::Participant(without, agent), true).await;
        waits_for(held, &executor, Follow::agent(helper)).await.unwrap();

        let held = Held::key(&executor, Key::Participant(with, agent), true).await;
        waits_for(held, &executor, Follow::session(with)).await.unwrap();
        world.kernel.stop_session(&alice, with).await.unwrap();
        world.kernel.stop_session(&alice, without).await.unwrap();
    }

    fn as_user(user: &User) -> SecurityContext {
        SecurityContext::new(ActorId::User(user.id))
    }

    fn refused_by_the_store(error: &Error) -> bool {
        matches!(error.downcast_ref::<StoreError>(), Some(StoreError::PermissionDenied(_)))
    }

    #[tokio::test]
    async fn whoever_may_change_the_session_takes_a_user_into_it_and_a_channel_at_once() {
        let kernel = owned_kernel(Default::default());
        let stores = kernel.entity_stores();
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(stores, &[&alice, &carol]).await;
        record_users(stores, &[&bob]).await;
        let session = create(&kernel, &as_user(&alice), session).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);
        let bob_id = ActorId::User(bob.id);
        assert!(
            kernel.views(Viewer::new(as_user(&bob))).session(session.id()).await.is_err(),
            "bob reads nothing of it before"
        );
        let mut events = kernel.event_bus().subscribe_all();

        let refused = session
            .add_participant(&as_user(&carol), bob_id, Some((main.id(), HistoryAccess::All)))
            .await
            .expect_err("a participant may not");
        assert!(refused_by_the_store(&refused), "{refused}");
        assert!(
            !session.session().participants.iter().any(|p| p.actor_id() == bob_id),
            "nothing was stored"
        );

        session
            .add_participant(&as_user(&alice), bob_id, Some((main.id(), HistoryAccess::All)))
            .await
            .expect("the owner may");
        assert!(
            session.session().participants.iter().any(|p| p.actor_id() == bob_id),
            "in the session"
        );
        assert!(main.participants().iter().any(|m| m.id == bob_id), "and in the channel");
        let members = stores
            .groups
            .get(&SecurityContext::system(), GroupId::of_session(session.id()))
            .await
            .unwrap()
            .members;
        assert!(members.contains(&bob_id), "the group of its participants follows");
        assert!(
            kernel.views(Viewer::new(as_user(&bob))).session(session.id()).await.is_ok(),
            "so he reads it now"
        );
        assert!(
            events.drain().await.iter().any(|e| matches!(
                e.about::<Session>(),
                Some((id, change))
                    if id == session.id()
                        && matches!(
                            change.update::<SessionUpdateEvent>(),
                            Some(SessionUpdateEvent::ParticipantJoined(p))
                                if p.actor_id() == bob_id
                        )
            )),
            "announced"
        );

        let again = session
            .add_participant(&as_user(&alice), bob_id, None)
            .await
            .expect_err("in it already");
        assert!(
            matches!(
                again.downcast_ref::<SessionError>(),
                Some(SessionError::AlreadyParticipant { .. })
            ),
            "{again}"
        );
        let approver = session
            .add_participant(&as_user(&alice), ActorId::System, None)
            .await
            .expect_err("only users and agents");
        assert!(
            matches!(
                approver.downcast_ref::<SessionError>(),
                Some(SessionError::CannotTakeIn(ActorId::System))
            ),
            "{approver}"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// Alice's session with carol in its channel "main" and in two that do not run once it is
    /// opened again: "unavailable", whose policy bob shared with alice and withdrew, and "deleted";
    /// her joins recorded in both (`out_of_service`).
    struct OutOfService {
        session: Arc<SessionLoop>,
        unavailable: ChannelId,
        deleted: ChannelId,
        /// Bob's policy, as withdrawn.
        withdrawn: ComponentBundle,
    }

    /// Issue 593: building again the channels left out holds each of them exclusively, so that
    /// nobody lets someone go from one meanwhile - letting go holds them shared.
    #[tokio::test]
    async fn building_again_the_channels_left_out_holds_them() {
        let world = World::new().await;
        let OutOfService { session, unavailable, .. } = out_of_service(&world).await;
        let executor = Arc::clone(world.kernel.procedures());
        let held = Held::key(&executor, Key::Channel(session.id(), unavailable), false).await;
        let starting = Start::left_out(session.id());
        waits_for(held, &executor, starting).await.expect("built again once it is let go");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    async fn out_of_service(world: &World) -> OutOfService {
        let bundles = &world.kernel.entity_stores().component_bundles;
        let bobs = World::as_user(world.bob);
        let mut shared = ComponentBundle {
            components: make_components(&[("policy", "broadcast_policy")]),
            security_attributes: attributes(Some(world.bob), &[world.alice]),
            ..make_bundle("bobs-policy", &Scope::GlobalScope)
        };
        bundles.create(&bobs, &mut shared).await.expect("bob shares a policy with alice");
        let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
        let alice = World::as_user(world.alice);
        let carol = ActorId::User(world.carol);
        let with_carol = |name| ChannelSpec { participants: vec![carol], ..ChannelSpec::new(name) };
        let by_bundle = ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: json!({ "name": "bobs-policy" }),
                ..ComponentDescriptor::new("policy", BUNDLE_REF_KIND)
            }],
        };
        let spec = ChannelSpec { components: by_bundle, ..with_carol("unavailable") };
        let unavailable = session.create_channel(&alice, spec).await.unwrap().id();
        let deleted = session.create_channel(&alice, with_carol("deleted")).await.unwrap().id();
        for channel in [unavailable, deleted] {
            carol_attending(world, channel, true).await;
        }
        assert!(session.delete_channel(&alice, deleted).await.unwrap(), "deleted");
        let unshared = attributes(Some(world.bob), &[]);
        let mut withdrawn = ComponentBundle { security_attributes: unshared, ..shared };
        bundles.update(&bobs, &mut withdrawn).await.expect("bob withdraws it");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        assert!(session.channel(unavailable).is_none(), "does not run");
        OutOfService { session, unavailable, deleted, withdrawn }
    }

    /// Waits until carol takes part in the history of `channel` (`HistoryStore::attending`) as
    /// `open` says.
    async fn carol_attending(world: &World, channel: ChannelId, open: bool) {
        let carol = ActorId::User(world.carol);
        let history = world.kernel.history_store();
        let attending = async || {
            let attending = history.attending(channel).await.unwrap().contains_key(&carol);
            (attending == open).then_some(())
        };
        let what = if open { "her join is recorded" } else { "her attendance ends" };
        eventually(Duration::from_secs(5), what, attending).await;
    }

    /// Issue 590: one let go from the session is let go from every channel of it - a running one,
    /// one that does not run, in its document and in the copy the session holds, and a deleted one
    /// as it is restored -, the leave is announced, and they are not taken into a channel again but
    /// through the session.
    #[tokio::test]
    async fn one_let_go_from_the_session_is_let_go_from_every_channel_of_it() {
        let world = World::new().await;
        let OutOfService { session, unavailable, deleted, .. } = out_of_service(&world).await;
        let alice = World::as_user(world.alice);
        let carol = ActorId::User(world.carol);
        let main = Arc::clone(&session.channels()[0]);
        let topics = vec![SubscriptionTopic::All];
        let mut hers = world.kernel.event_bus().subscribe(World::as_user(world.carol), topics);

        session.remove_participant(&alice, carol).await.expect("the owner lets her go");

        assert!(!session.session().takes_part(carol), "out of the session");
        assert!(!main.channel().lists(carol), "out of a running channel");
        let channels = world.entity_store::<Channel>();
        let stored = channels.get(&World::system(), unavailable).await.unwrap();
        assert!(!stored.lists(carol), "out of the document of one that does not run");
        let (held, _) = session.listed_channel(unavailable).expect("listed");
        assert!(!held.lists(carol), "and of the copy the session holds");
        let members = world
            .entity_store::<Group>()
            .get(&World::system(), GroupId::of_session(session.id()))
            .await
            .unwrap()
            .members;
        assert!(!members.contains(&carol), "the group of its participants follows");
        let left = |event: &GlobalEvent| {
            let update = event.about::<Session>().and_then(|(_, c)| c.update());
            matches!(update, Some(SessionUpdateEvent::ParticipantLeft(id)) if id == carol)
        };
        assert!(hers.drain().await.iter().any(left), "announced, to her as well");

        let restored = session.restore_channel(&alice, deleted).await.expect("restored").channel();
        assert!(!restored.lists(carol), "let go from a deleted one as it is restored");
        let former = restored.former.iter().find(|f| f.participant.actor_id() == carol);
        let former = former.expect("kept as a former participant there");
        assert_eq!(former.left.by, ActorId::System, "removed by the kernel, as it is restored");
        let again = session.remove_participant(&alice, carol).await.expect_err("let go already");
        assert!(
            matches!(again.downcast_ref(), Some(SessionError::NotAParticipant { .. })),
            "{again}"
        );
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 659: someone is let go from a session that does not run without its starting - leaving
    /// a channel by their own act, and let go from the session while a channel lists them -, out of
    /// the documents, their leaves recorded at once in the name of whoever let them go and their
    /// attendance ended; a thread they take part in alone is not left, as in a running channel.
    #[tokio::test]
    async fn someone_is_let_go_from_a_session_that_does_not_run_without_starting_it() {
        let world = World::new().await;
        let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        let alice = World::as_user(world.alice);
        let (bob, carol) = (ActorId::User(world.bob), ActorId::User(world.carol));
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let procedures = world.kernel.procedures();
        let not_started = async || !world.kernel.stop_session(&alice, id).await.unwrap();
        let history = world.kernel.history_store();
        let left_by = async |participant: ActorId| -> Vec<ActorId> {
            let page = history.page(main, &Reader::Channel, Position::START, None, 1000, None);
            let page = page.await.unwrap();
            let left = page.items.iter().filter_map(|item| match &item.event {
                ActorEvent::ParticipantLeft { participant: who, .. } if *who == participant => {
                    Some(item.context.sender_id)
                }
                _ => None,
            });
            left.collect()
        };

        let line = ThreadId::line(main);
        let leaving = LetGoFromThread::removed(&alice, id, main, line, bob);
        let refused = procedures.run(leaving).await.expect_err("his one thread").untyped();
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::LastThread { .. })),
            "{refused}"
        );
        let hers = World::as_user(world.carol);
        procedures.run(LetGo::leaving(&hers, id, carol, Some(main))).await.expect("she leaves");
        assert!(not_started().await, "not started for her to leave the channel");
        assert_eq!(left_by(carol).await, [carol], "recorded at once, as hers");

        procedures.run(LetGo::removed(&alice, id, bob, None)).await.expect("let go");
        assert!(not_started().await, "nor to let him go from the session");
        let sessions = &world.kernel.entity_stores().sessions;
        assert!(!sessions.get(&alice, id).await.unwrap().takes_part(bob), "out of the session");
        let channels = &world.kernel.entity_stores().channels;
        assert!(!channels.get(&alice, main).await.unwrap().lists(bob), "and of its channel");
        assert_eq!(left_by(bob).await, [ActorId::User(world.alice)], "recorded there, as alice's");
        let attending = history.attending(main).await.unwrap();
        assert!(!attending.contains_key(&bob) && !attending.contains_key(&carol), "nobody attends");
    }

    /// Issue 659: someone is taken into a session that does not run, and into its channel, without
    /// starting it - into the documents, their join recorded at once in the history, in the name of
    /// whoever took them in, with what they were given -, into a further thread of it the same way,
    /// and refused twice, as a running channel refuses them; as the session runs again, they take
    /// part where their joins were recorded.
    #[tokio::test]
    async fn someone_is_taken_into_a_session_that_does_not_run_without_starting_it() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let (id, channel) = (session.id(), main.id());
        let founders = vec![ActorId::User(world.alice)];
        let spec = ThreadSpec { founders, ..ThreadSpec::new(main.at_the_line(world.alice).await) };
        let thread = session.open_thread(&alice, channel, spec).await.expect("opened");
        drop((session, main));
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let procedures = world.kernel.procedures();
        let not_started = async || !world.kernel.stop_session(&alice, id).await.unwrap();
        let history = world.kernel.history_store();
        let carol = ActorId::User(world.carol);
        let line = ThreadId::line(channel);

        let into = Some((channel, HistoryAccess::All));
        procedures.run(TakeIn::added(&alice, id, carol, into)).await.expect("taken in");
        assert!(not_started().await, "not started to take her in");
        let sessions = &world.kernel.entity_stores().sessions;
        assert!(sessions.get(&alice, id).await.unwrap().takes_part(carol), "into the session");
        let channels = &world.kernel.entity_stores().channels;
        assert!(channels.get(&alice, channel).await.unwrap().lists(carol), "and its channel");
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let recorded: Vec<_> = page
            .await
            .unwrap()
            .items
            .iter()
            .filter_map(|item| match &item.event {
                ActorEvent::HistoryShared { participant, from, by, .. }
                    if *participant == carol =>
                {
                    Some(("given", *from, *by))
                }
                ActorEvent::ParticipantJoined { participant, .. } if *participant == carol => {
                    Some(("joined", Position::START, item.context.sender_id))
                }
                _ => None,
            })
            .collect();
        let hers = ActorId::User(world.alice);
        let expected = [("given", Position::START, hers), ("joined", Position::START, hers)];
        assert_eq!(recorded, expected, "given the history and joined at once, as alice's");
        let attending = history.attending(channel).await.unwrap();
        assert_eq!(attending.get(&carol), Some(&BTreeSet::from([line])), "attending the line");
        let again = procedures.run(TakeIn::added(&alice, id, carol, into)).await;
        let refused = again.expect_err("in it already").untyped();
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::AlreadyParticipant { .. })),
            "{refused}"
        );

        let taking = TakeIntoThread::added(&alice, id, channel, thread, carol);
        procedures.run(taking).await.expect("into the thread");
        assert!(not_started().await, "nor to take her into a thread");
        let both = BTreeSet::from([line, thread]);
        let attending = history.attending(channel).await.unwrap();
        assert_eq!(attending.get(&carol), Some(&both), "attending both");
        let taking = TakeIntoThread::added(&alice, id, channel, thread, carol);
        let refused = procedures.run(taking).await.expect_err("there already").untyped();
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::AlreadyInThread { .. })),
            "{refused}"
        );

        let session = world.kernel.open_session(&alice, id).await.unwrap();
        let main = session.channel(channel).expect("runs");
        assert_eq!(
            main.threads_taken_part_in(carol).await,
            both,
            "she takes part where she joined"
        );
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issue 659: one let go from a channel that did not run whose leave its history did not
    /// record, taken in again before it runs, has that leave recorded first, in the system's name,
    /// as building the channel would record it (`reconcile_stored`), so that the join opens
    /// their attendance anew.
    #[tokio::test]
    async fn one_taken_in_again_whose_leave_was_not_recorded_has_it_recorded_first() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, channel) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let bob = ActorId::User(world.bob);
        // Out of the document alone - its history not stored, as a failed store would leave it.
        let document = world.kernel.entity_stores().channels.get(&alice, channel).await.unwrap();
        let controller = world.kernel.session_manager().channel_controller(document).await;
        let system = SecurityContext::system();
        controller.remove_participant(&system, bob, ActorId::User(world.alice)).await.unwrap();
        let history = world.kernel.history_store();
        assert!(history.attending(channel).await.unwrap().contains_key(&bob), "still attending");

        let into = Some((channel, HistoryAccess::None));
        let adding = TakeIn::added(&alice, id, bob, into);
        world.kernel.procedures().run(adding).await.expect("taken in again");
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let recorded: Vec<_> = page
            .await
            .unwrap()
            .items
            .iter()
            .filter_map(|item| match &item.event {
                ActorEvent::ParticipantLeft { participant, .. } if *participant == bob => {
                    Some(("left", item.context.sender_id))
                }
                ActorEvent::ParticipantJoined { participant, .. } if *participant == bob => {
                    Some(("joined", item.context.sender_id))
                }
                _ => None,
            })
            .collect();
        let hers = ActorId::User(world.alice);
        let expected = [("joined", hers), ("left", ActorId::System), ("joined", hers)];
        assert_eq!(recorded, expected, "his leave recorded before he joins again");
    }

    /// Issue 659: a leave its history missed - one let go from a channel that did not run whose
    /// leave was not stored - is recorded, in the system's name, as soon as any procedure reaches
    /// the channel while it does not run (`ChannelAt::stopped`), as building it would record it.
    #[tokio::test]
    async fn a_leave_the_history_missed_is_recorded_as_a_procedure_reaches_the_channel() {
        use crate::session::procedure::thread;
        use caelumora_domain::channel::ThreadOrigin;
        use caelumora_domain::message::MessageId;
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, channel) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let bob = ActorId::User(world.bob);
        // Out of the document alone - its history not stored, as a failed store would leave it.
        let document = world.kernel.entity_stores().channels.get(&alice, channel).await.unwrap();
        let controller = world.kernel.session_manager().channel_controller(document).await;
        let system = SecurityContext::system();
        controller.remove_participant(&system, bob, ActorId::User(world.alice)).await.unwrap();
        let history = world.kernel.history_store();
        assert!(history.attending(channel).await.unwrap().contains_key(&bob), "still attending");

        let origin = ThreadOrigin { thread: ThreadId::line(channel), message: MessageId::new() };
        let opening = thread::Open::new(&alice, id, channel, ThreadSpec::new(origin));
        world.kernel.procedures().run(opening).await.expect_err("at a message never said");
        assert!(
            !history.attending(channel).await.unwrap().contains_key(&bob),
            "his leave recorded"
        );
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let page = page.await.unwrap();
        let left = page.items.iter().find_map(|item| match &item.event {
            ActorEvent::ParticipantLeft { participant, .. } if *participant == bob => {
                Some(item.context.sender_id)
            }
            _ => None,
        });
        assert_eq!(left, Some(ActorId::System), "in the system's name");
    }

    /// Issues 590, 659: a leave its history missed - one let go while their channel did not run,
    /// their leave not stored - is recorded in the system's name as the channel is built, before
    /// its actors start, and nothing runs for them.
    #[tokio::test]
    async fn a_leave_the_history_missed_is_recorded_as_the_channel_is_built() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, channel) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let bob = ActorId::User(world.bob);
        // Out of the document alone - its history not stored, as a failed store would leave it.
        let document = world.kernel.entity_stores().channels.get(&alice, channel).await.unwrap();
        let controller = world.kernel.session_manager().channel_controller(document).await;
        let system = SecurityContext::system();
        controller.remove_participant(&system, bob, ActorId::User(world.alice)).await.unwrap();

        let session = world.kernel.open_session(&alice, id).await.unwrap();
        let history = world.kernel.history_store();
        assert!(
            !history.attending(channel).await.unwrap().contains_key(&bob),
            "his leave recorded"
        );
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let page = page.await.unwrap();
        let left = page.items.iter().find_map(|item| match &item.event {
            ActorEvent::ParticipantLeft { participant, .. } if *participant == bob => {
                Some(item.context.sender_id)
            }
            _ => None,
        });
        assert_eq!(left, Some(ActorId::System), "in the system's name");
        let main = session.channel(channel).expect("built");
        assert!(main.user_actor(world.bob).is_none(), "nothing runs for him");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issue 659: one the channel lists without a membership - their leave recorded but the
    /// document not changed, a store having failed in between - joins the line as the channel is
    /// built, in the system's name, so that whom it lists takes part.
    #[tokio::test]
    async fn one_listed_without_a_membership_joins_the_line_as_the_channel_starts() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, channel) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let bob = ActorId::User(world.bob);
        let line = ThreadId::line(channel);
        let kernel = &world.kernel;
        let document = world.kernel.entity_stores().channels.get(&alice, channel).await.unwrap();
        let controller = kernel.session_manager().channel_controller(document).await;
        let state = kernel.channel_states().controller(&controller).await.unwrap();
        state.take_stored().await.unwrap();
        let announcing = state.in_systems_name();
        let end = state.read(|state| state.history().end()).await;
        let threads = BTreeSet::from([line]);
        let left = state.leave(bob, "bob".to_string(), end, &announcing).await;
        left.stored.unwrap();
        let history = world.kernel.history_store();
        assert!(!history.attending(channel).await.unwrap().contains_key(&bob), "no membership");

        let session = world.kernel.open_session(&alice, id).await.unwrap();
        let main = session.channel(channel).expect("runs");
        assert!(main.participant_ids().contains(&bob), "he takes part");
        // Recorded by the channel's `run` as it starts him.
        eventually(Duration::from_secs(5), "attending the line", async || {
            (history.attending(channel).await.unwrap().get(&bob) == Some(&threads)).then_some(())
        })
        .await;
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let page = page.await.unwrap();
        let mut joined_by = page.items.iter().filter_map(|item| match &item.event {
            ActorEvent::ParticipantJoined { participant, .. } if *participant == bob => {
                Some(item.context.sender_id)
            }
            _ => None,
        });
        assert_eq!(
            joined_by.next_back(),
            Some(ActorId::System),
            "joined again, in the system's name"
        );
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issues 590, 659: a channel that did not run as someone was let go from its session records
    /// their leave once, so that their attendance ends there - one whose components could not be
    /// read, at once in the name of who let them go, as a running one records it; one deleted, as
    /// it is restored, in the system's name.
    #[tokio::test]
    async fn a_channel_that_did_not_run_records_the_leave_once() {
        let world = World::new().await;
        let OutOfService { session, unavailable, deleted, withdrawn } =
            out_of_service(&world).await;
        let alice = World::as_user(world.alice);
        let carol = ActorId::User(world.carol);
        session.remove_participant(&alice, carol).await.expect("the owner lets her go");

        let reshared = attributes(Some(world.bob), &[world.alice]);
        let mut shared = ComponentBundle { security_attributes: reshared, ..withdrawn };
        let bundles = &world.kernel.entity_stores().component_bundles;
        bundles.update(&World::as_user(world.bob), &mut shared).await.expect("shared again");
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        assert!(session.channel(unavailable).is_some(), "runs again");
        session.restore_channel(&alice, deleted).await.expect("restored");

        let history = world.kernel.history_store();
        for (channel, by) in [(unavailable, ActorId::User(world.alice)), (deleted, ActorId::System)]
        {
            carol_attending(&world, channel, false).await;
            let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
            let page = page.await.unwrap();
            let left: Vec<ActorId> = page
                .items
                .iter()
                .filter_map(|item| match &item.event {
                    ActorEvent::ParticipantLeft { participant, .. } if *participant == carol => {
                        Some(item.context.sender_id)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(left, [by], "once, in the name of who let her go");
        }
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 590: one an owner takes into the session and a channel, whose actor cannot start -
    /// no agent runs in this world -, is rolled back out of the session as well, the group of its
    /// participants following, and the leave announced.
    #[tokio::test]
    async fn one_the_channel_cannot_take_in_is_rolled_back_out_of_the_session() {
        let world = World::new().await;
        let hers = world.personality("hers", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &hers).await);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let alice = World::as_user(world.alice);
        let mut events = world.kernel.event_bus().subscribe_all();

        let into = Some((main.id(), HistoryAccess::All));
        session.add_participant(&alice, helper, into).await.expect_err("it cannot start");

        assert!(!session.session().takes_part(helper), "rolled back out of the session");
        assert!(!main.channel().lists(helper), "and out of the channel");
        let members = world
            .entity_store::<Group>()
            .get(&World::system(), GroupId::of_session(session.id()))
            .await
            .unwrap()
            .members;
        assert!(!members.contains(&helper), "the group of its participants follows");
        let left = |event: &GlobalEvent| {
            let update = event.about::<Session>().and_then(|(_, c)| c.update());
            matches!(update, Some(SessionUpdateEvent::ParticipantLeft(id)) if id == helper)
        };
        assert!(events.drain().await.iter().any(left), "announced");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 639: one taken into a channel of a session that does not run, whose join the channel's
    /// state cannot record, is taken back out of the channel's document at once - the one step of
    /// taking them in, all or nothing - and out of the session by the procedure's compensation.
    #[tokio::test]
    async fn one_whose_join_cannot_be_recorded_is_taken_back_out_of_a_channel_that_does_not_run() {
        let states = FailingStates::over(&Arc::new(MemoryStore::new()));
        let entities = Arc::new(MemoryStore::new());
        let rules = Arc::new(ConfidentialityRules::default());
        let (store, memberships) =
            owned_stores(entities, Arc::<FailingStates>::clone(&states), rules);
        let kernel = TestKernel { store, memberships, ..Default::default() }.build();
        let stores = kernel.entity_stores();
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(stores, &[&alice]).await;
        record_users(stores, &[&bob]).await;
        let hers = as_user(&alice);
        let session = create(&kernel, &hers, session).await.unwrap();
        let (id, main) = (session.id(), session.channels()[0].id());
        kernel.stop_session(&hers, id).await.unwrap();

        states.fail(true);
        let bob_id = ActorId::User(bob.id);
        let adding = TakeIn::added(&hers, id, bob_id, Some((main, HistoryAccess::All)));
        kernel.procedures().run(adding).await.expect_err("his join cannot be recorded");
        states.fail(false);

        let system = SecurityContext::system();
        let channel = stores.channels.get(&system, main).await.unwrap();
        assert!(!channel.lists(bob_id), "taken back out of the channel");
        let session = stores.sessions.get(&system, id).await.unwrap();
        assert!(!session.takes_part(bob_id), "and out of the session");
    }

    /// Issue 590: a session hears none of its own announcements - its controller holds every
    /// change of it live already, and whom it takes in it follows where it takes them in -, so
    /// that a join announced after the leave that followed it does not list the one let go again.
    #[tokio::test]
    async fn a_join_heard_of_after_the_leave_does_not_list_the_one_let_go_again() {
        let world = World::new().await;
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let alice = World::as_user(world.alice);
        let bob = ActorId::User(world.bob);
        session.remove_participant(&alice, bob).await.expect("the owner lets him go");

        let joined = SessionUpdateEvent::ParticipantJoined(Participant::User(world.bob));
        let joined = GlobalEvent::updated::<Session>(&session.id(), &joined);
        world.kernel.event_bus().announce(joined, &*session.session());
        // Time for the session to hear of it.
        time::sleep(Duration::from_millis(100)).await;

        assert!(!session.session().takes_part(bob), "still let go");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 590: one let go from the session whom a channel failed to let go - nothing rolls them
    /// back into the session - is let go from it by asking again: by whoever may change it, since
    /// by their own act they no longer reach the session, as letting go opens it (issue 593).
    #[tokio::test]
    async fn asking_again_finishes_letting_go_where_a_channel_failed() {
        let world = World::new().await;
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let bob = ActorId::User(world.bob);
        // Out of the session, as letting go leaves one whose channel failed to store.
        session.controller().remove_participant(&World::system(), bob).await.unwrap();
        assert!(main.channel().lists(bob), "still in its channel");

        let unreached = session.leave(&World::as_user(world.bob), bob).await.expect_err("unread");
        assert!(matches!(unreached.downcast_ref(), Some(SessionError::NotFound(_))), "{unreached}");
        let alice = World::as_user(world.alice);
        session.remove_participant(&alice, bob).await.expect("she finishes it");
        assert!(!main.channel().lists(bob), "out of the channel too");
        let again = session.remove_participant(&alice, bob).await.expect_err("nowhere");
        assert!(
            matches!(again.downcast_ref(), Some(SessionError::NotAParticipant { .. })),
            "{again}"
        );
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn whom_the_access_list_lets_join_takes_themselves_in_and_uses_up_an_invitation() {
        let kernel = owned_kernel(Default::default());
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        let (bob_id, carol_id) = (ActorId::User(bob.id), ActorId::User(carol.id));
        let invited = |mut attributes: SecurityAttributes| {
            attributes.acl.push(AclEntry::invitation(bob_id));
            attributes
        };
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        record_users(kernel.entity_stores(), &[&bob, &carol]).await;
        session.security_attributes = invited(session.security_attributes);
        let channel = Channel {
            security_attributes: invited(main_channel(&session).security_attributes),
            ..main_channel(&session)
        };
        let session =
            kernel.create_session(&as_user(&alice), session, vec![channel]).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);

        let uninvited = session
            .join(&as_user(&carol), carol_id, Some(main.id()))
            .await
            .expect_err("carol is not let in");
        // Neither invited nor reading it, she does not find it, as joining reaches it (issue 593).
        assert!(matches!(uninvited.downcast_ref(), Some(SessionError::NotFound(_))), "{uninvited}");
        let for_another = session
            .join(&as_user(&bob), carol_id, None)
            .await
            .expect_err("bob joins as himself alone");
        assert!(refused_by_the_store(&for_another), "{for_another}");

        session.join(&as_user(&bob), bob_id, Some(main.id())).await.expect("bob is invited");
        assert!(
            session.session().participants.iter().any(|p| p.actor_id() == bob_id),
            "in the session"
        );
        assert!(main.participants().iter().any(|m| m.id == bob_id), "and in the channel");
        assert!(
            !session.session().security_attributes.acl.contains(&AclEntry::invitation(bob_id)),
            "his invitation is used up"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// Deletes `agent` and waits until its actor stopped in `channel`: the
    /// session follower heard of the deletion.
    async fn deleted_stops_in(
        kernel: &Kernel,
        ctx: &SecurityContext,
        agent: AgentId,
        channel: &ChannelLoop,
    ) {
        assert!(kernel.agent_manager().delete(ctx, agent).await.expect("deleted"));
        let stopped =
            async || (!channel.participant_ids().contains(&ActorId::Agent(agent))).then_some(());
        let heard = "its actor stops: the follower heard of it";
        eventually(Duration::from_secs(2), heard, stopped).await;
    }

    #[tokio::test]
    async fn an_agent_taken_in_later_is_followed_as_one_taken_in_from_the_start() {
        let kernel = test_kernel();
        // Followed as the programs follow them (issue 593).
        let _followed = SessionFollower::spawn(&kernel);
        let helper = stored_agent(
            kernel.entity_stores(),
            "helper",
            make_personality("plain"),
            ActorId::User(UserId::new()),
        )
        .await;
        let actor = ActorId::Agent(helper.id);
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let main = Arc::clone(&session.channels()[0]);
        let mut events = kernel.event_bus().subscribe_all();
        // Running, with the participants it had as it started.
        time::sleep(Duration::from_millis(50)).await;

        session
            .add_participant(&ctx, actor, Some((main.id(), HistoryAccess::All)))
            .await
            .expect("taken in");
        assert!(main.participant_ids().contains(&actor), "it runs in the channel");
        // Announced, and followed by the session follower as any agent.
        let announced = |events: &[GlobalEvent]| {
            events.iter().any(|e| {
                matches!(
                    e.about::<Session>()
                        .and_then(|(_, change)| change.update::<SessionUpdateEvent>()),
                    Some(SessionUpdateEvent::ParticipantJoined(p)) if p.actor_id() == actor
                )
            })
        };
        assert!(announced(&events.drain().await), "announced");
        time::sleep(Duration::from_millis(50)).await;

        deleted_stops_in(&kernel, &ctx, helper.id, &main).await;
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }
}
