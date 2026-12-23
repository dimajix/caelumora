//! The procedures of a thread (issue 593): opening a thread of a channel with its
//! founders, and closing it once nobody takes part in it - with the agents it owns (issue 598).
//!
//! Opening holds the new thread exclusively - its id chosen before -, the thread it is opened at
//! shared, so that it is not closed meanwhile, and its founders; closing holds the thread
//! exclusively, and what letting each agent it owns go needs. Whoever lets someone go holds the
//! threads they take part in shared, until they have left (`participant::LetGo`), so that a thread
//! is closed only once whoever left it has left. Both are procedures within the session
//! (`InSession`), which reaches it for them, running or not (issue 659): a running channel opens
//! and closes the thread, enforcing who may (`ChannelLoop::open_thread`, `close_thread`); of one
//! that does not run, its state records it at once, asked as a running one asks it. A plugin's
//! procedure may have a thread opened within a change of its own (issue 558's sub-agents).

use super::in_session::{ChannelAt, InSession, Reach, Reaching, SessionAt};
use super::participant::{
    let_go_from_session, lock_letting_go, require_thread_entry, take_into_channel,
    take_into_session, take_into_thread, Entry, Exit, ThreadEntry,
};
use crate::kernel::Kernel;
use crate::session::channel::{
    self, require_opening, require_origin, ChannelController, ChannelStateController, ThreadSpec,
};
use crate::session::{SessionError, SessionLoop};
use anyhow::Error;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::{ChannelId, ChannelState, HistoryAccess, ThreadId};
use caelumora_domain::history::Reader;
use caelumora_domain::lock::Key;
use caelumora_domain::session::SessionId;
use caelumora_entity::compensation::CompensationLog;
use caelumora_locks::{Conflict, Locked, Locks};
use caelumora_security::SecurityContext;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::{info, warn};

/// Opens a thread of a channel as its spec says on behalf of `context`, with its founders - whom
/// `context` acts for, or their own agents (`open`) -, the session running or not: one that does
/// not run is not started (issue 659). The entry point of whoever opens a thread at a message said
/// already - a frontend -, which asks of a person that it was said where the thread is to hang
/// (`require_origin`, issue 595). Holds the new thread, its id chosen before it is opened, until
/// its founders are taken in.
pub struct Open {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
    /// Chosen before it is opened, so that it is held before anyone can find it.
    thread: ThreadId,
    spec: ThreadSpec,
}

impl Open {
    /// Opens a thread of `channel` of `session` as `spec` says, on behalf of `context`.
    pub fn new(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        spec: ThreadSpec,
    ) -> Self {
        let context = context.clone();
        Self { context, session, channel, thread: ThreadId::new(), spec }
    }
}

procedure_in_session!(Open);

#[async_trait]
impl InSession for Open {
    type Plan = ();
    type Output = ThreadId;

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        locks.exclusive(Key::Thread(self.session, self.channel, self.thread))?;
        locks.shared(Key::Thread(self.session, self.channel, self.spec.origin.thread))?;
        for founder in &self.spec.founders {
            locks.exclusive(Key::Participant(self.session, *founder))?;
        }
        Ok(())
    }

    /// Asks of a person that the message the thread is to hang at was said there, once they reach
    /// the channel and may open a thread there (`require_origin`, issue 595); then opens it as
    /// `open` does. Not of an agent, whose tool opens a thread while the message with its call may
    /// still be on its way.
    ///
    /// # Errors
    /// As `open` and `require_origin`.
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<ThreadId, SessionError> {
        let Self { context, channel, thread, spec, .. } = self;
        let reached = session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
        require_opening_in(kernel, &reached, &context, &spec).await?;
        require_origin(kernel.history_store().as_ref(), channel, &context, spec.origin).await?;
        open_in(log, kernel, &session, &reached, &context, locks, thread, &spec).await?;
        Ok(thread)
    }
}

/// Opens thread `thread` of `channel` of `session` as `spec` says, on behalf of `context`, with its
/// founders - whom `context` acts for, or agents of their own -, each once, for a procedure that
/// holds the thread exclusively, the one it is opened at and its founders (`Open`), or a founder
/// nobody knows yet, an agent just made (the sub-agents' start): `locks` give the proofs of what
/// its steps change. A thread that owns the agents it is
/// founded with (`ThreadSpec::owns_founders`, issue 598) is founded only with agents that take part
/// in the session not yet - that they were made for it alone is its opener's to promise. A founder
/// new to the channel takes part in the thread alone; one who takes part in the channel already
/// takes part in it as well (issue 602). Everything is asked before anything is stored - but the
/// leaves the history of a channel that does not run missed, which reaching it records as it takes
/// it over (`ChannelAt::stopped`): whether `context` may open it there (`require_opening` - a
/// running channel asks it again as it opens it), that each agent it is to own takes part in the
/// session not yet, what taking each founder who takes part already into the thread asks
/// (`participant::require_thread_entry`), and what taking each newcomer in asks, as each is taken
/// into the session (`participant::take_into_session`); then the thread is opened - by a running
/// channel (`ChannelLoop::open_thread`), in one that does not run recorded at once by its state in
/// the name of `context` (`ChannelStateController::open`, issue 659) -, each newcomer taken into
/// the channel as one (`participant::take_into_channel`) and each founder who takes part already
/// into the thread (`participant::take_into_thread`). Each step is taken back by `log`, the last
/// first, if a later step fails - a founder as if never taken in, the thread closed in the name of
/// `context`, who opened it: by a running channel, refused while anyone takes part
/// (`ChannelLoop::close_thread`), in one that does not run its closing recorded at once. Last, as
/// nothing fails after it, the thread draws in the author of the message it hangs at, where its
/// circle is open (`ChannelLoop::draw_in_author`, `draw_in_author`, issue 602).
///
/// # Errors
/// `SessionError::Failed`, its cause `Uncovered`, if `locks` do not hold the thread exclusively;
/// `ChannelNotFound` for a channel `context` may not read; `AlreadyParticipant` for an agent it is
/// to own that takes part in the session already; as `require_opening`,
/// `participant::require_thread_entry`, `participant::take_into_session`,
/// `ChannelLoop::open_thread`, `participant::take_into_channel` and
/// `participant::take_into_thread`; what reading or storing the state of a channel that does not
/// run reports.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
pub async fn open(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    context: &SecurityContext,
    locks: &Locks<'_>,
    channel: ChannelId,
    thread: ThreadId,
    spec: &ThreadSpec,
) -> Result<(), SessionError> {
    let channel = session.channel_for(kernel, context, channel, Reaching::Reading).await?;
    require_opening_in(kernel, &channel, context, spec).await?;
    open_in(log, kernel, session, &channel, context, locks, thread, spec).await
}

/// Whether `context` may open a thread as `spec` says in `channel`, reached already
/// (`require_opening`).
///
/// # Errors
/// As `require_opening`.
async fn require_opening_in(
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    spec: &ThreadSpec,
) -> Result<(), SessionError> {
    let listed = channel.controller().load();
    let open = channel.state().read(|state| state.is_open(spec.origin.thread)).await;
    let access = kernel.access_policy();
    require_opening(access.as_ref(), context, &listed, spec.origin, open).await?;
    Ok(())
}

/// Opens `thread` of `channel`, reached by `context` already, which may open it there, as `open`
/// does.
///
/// # Errors
/// As `open`, but for `require_opening`.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
async fn open_in(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionAt,
    channel: &ChannelAt,
    context: &SecurityContext,
    locks: &Locks<'_>,
    thread: ThreadId,
    spec: &ThreadSpec,
) -> Result<(), SessionError> {
    let listed = channel.controller().load();
    let opened = locks.locked(Key::Thread(listed.session_id, listed.id, thread))?;
    // What a thread owns, it lets go and deletes as it is closed (issue 598): no agent that takes
    // part in the session already.
    let in_session = session.controller().load();
    let owned = spec.owned().into_iter().map(ActorId::Agent);
    if let Some(there) = owned.into_iter().find(|owned| in_session.takes_part(*owned)) {
        let id = in_session.id;
        return Err(SessionError::AlreadyParticipant { session: id, participant: there });
    }
    // Each once, in the order named.
    let mut named = HashSet::new();
    let founders = spec.founders.iter().copied().filter(|founder| named.insert(*founder));
    // Who takes part in the channel already is taken into the thread as well (issue 602).
    let (taking_part, newcomers): (Vec<ActorId>, Vec<ActorId>) =
        founders.partition(|founder| listed.lists(*founder));
    let mut joining = Vec::with_capacity(taking_part.len());
    for founder in taking_part {
        let founding = ThreadEntry::Founding;
        let asking = require_thread_entry(kernel, &listed, context, founder, founding);
        joining.push(asking.await?);
    }
    let founding = Entry::FoundingThread;
    let into = Some(channel);
    let mut asked = Vec::with_capacity(newcomers.len());
    for founder in newcomers {
        let taking_in = take_into_session(log, kernel, session, context, founder, founding, into);
        asked.push(taking_in.await?);
    }
    // Opened before its founders are taken into it, as they take part in it; a channel that
    // stopped meanwhile refuses them as they are.
    match channel {
        ChannelAt::Running(running) => {
            let opening = running.open_thread(&opened, context, thread, spec).await?;
            log.keep("opening a thread", opening).carried_out().await;
        }
        ChannelAt::Stopped(_, state) => {
            let opening = spec.opening(context.caller_id);
            let line = ThreadId::line(listed.id);
            let announcing = kernel.actor_directory().answering(&listed, context, line).await;
            state.open(thread, opening, &announcing).await.stored?;
            let state = Arc::clone(state);
            let (id, by) = (listed.id, context.caller_id);
            info!("Thread {} opened in channel {}, which does not run, by {}", thread, id, by);
            log.record("opening a thread", async move {
                let closed = state.close(thread, &announcing).await;
                closed.map(|closed| closed.stored).transpose()?;
                Ok(())
            });
        }
    }
    let line = (channel, HistoryAccess::None, thread);
    for founder in asked {
        take_into_channel(log, kernel, session, context, locks, founder, founding, line).await?;
    }
    for founder in joining {
        take_into_thread(log, kernel, channel, context, founder, thread).await?;
    }
    match channel {
        ChannelAt::Running(running) => {
            running.draw_in_author(context, thread).await.carried_out().await;
        }
        ChannelAt::Stopped(controller, state) => {
            draw_in_author(kernel, controller, state, context, thread).await;
        }
    }
    Ok(())
}

/// Takes into `thread`, just opened in the channel `controller` holds the document of, which does
/// not run, its state `state` taken over, the author of the message it hangs at, as far as the
/// thread draws them in (`ChannelStateController::draws_in`, issue 602), as a running channel
/// draws them in (`ChannelLoop::draw_in_author`): one the channel lists, who takes part in it,
/// recorded at once in the name of `context`'s caller, who opened it
/// (`ChannelStateController::join_thread`, issue 659). Nobody for a message not in the history;
/// what cannot be read or stored is logged and draws in nobody, as a running channel logs it.
async fn draw_in_author(
    kernel: &Kernel,
    controller: &Arc<ChannelController>,
    state: &Arc<ChannelStateController>,
    context: &SecurityContext,
    thread: ThreadId,
) {
    let channel = controller.load();
    let drawn = async {
        let origin = state.read(|state| state.opening(thread).map(|opening| opening.origin)).await;
        let Some(origin) = origin else { return Ok(None) };
        let histories = kernel.history_store();
        let said = histories.said(channel.id, &Reader::Channel, origin.message).await?;
        let author = said.and_then(|(_, item)| item.event().said().map(|said| said.sender_id));
        let listed = channel.participants.iter().find(|p| Some(p.actor_id()) == author);
        let Some(listed) = listed else { return Ok(None) };
        let resolving =
            kernel.actor_directory().resolve(listed, channel.session_id, Some(channel.id));
        let Some(resolved) = resolving.await? else { return Ok(None) };
        let several = resolved.takes_part_in_several_threads(kernel.agent_kinds());
        let draws = state.draws_in(resolved.actor_id(), thread, several).await;
        Ok::<_, SessionError>(draws.then_some((resolved.actor_id(), several)))
    };
    let resolved = match drawn.await {
        Ok(drawn) => drawn,
        Err(e) => {
            warn!("Cannot draw the author into thread {} of channel {}: {}", thread, channel.id, e);
            None
        }
    };
    let Some((author, several)) = resolved else { return };
    let directory = kernel.actor_directory();
    let name = directory.named(author).await;
    let announcing = directory.answering(&channel, context, ThreadId::line(channel.id)).await;
    let joined = state.join_thread(author, name, thread, several, &announcing).await;
    if let Err(e) = joined.map_err(Error::from).and_then(|joined| Ok(joined.stored?)) {
        warn!("Cannot draw the author into thread {} of channel {}: {}", thread, channel.id, e);
    }
}

/// Closes a thread of a channel on behalf of `context`, once nobody takes part in it, the session
/// running or not - one that does not run is not started (issue 659): in a running channel `run`
/// closes it (`ChannelLoop::close_thread`), and the procedure holds it until then; in one that does
/// not run, its closing is recorded at once by the channel's state
/// (`ChannelStateController::close`), asked as a running channel asks it
/// (`channel::require_closing`). A thread that owns agents (`Opening::owned`, issue 598) is closed
/// with them: each let go from the session first - by its own act, as an agent of whom `context`
/// acts for leaves, or as the kernel's own context has anyone leave -, since the session lets no
/// deleted agent go and closing waits for nobody to take part; then each deleted; the thread closed
/// last, so that a closing that stops half-way leaves it open, its delegation still to be ended -
/// let go, it is announced again as its channel starts. `false` if it is not open.
pub struct Close {
    context: SecurityContext,
    session: SessionId,
    channel: ChannelId,
    thread: ThreadId,
}

impl Close {
    /// Closes `thread` of `channel` of `session` on behalf of `context`.
    pub fn new(
        context: &SecurityContext,
        session: SessionId,
        channel: ChannelId,
        thread: ThreadId,
    ) -> Self {
        Self { context: context.clone(), session, channel, thread }
    }
}

procedure_in_session!(Close);

#[async_trait]
impl InSession for Close {
    type Plan = ();
    type Output = bool;

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.session, by: Reaching::Reading }
    }

    /// The thread exclusively; in a session that runs, what letting each agent it owns go needs
    /// (`participant::lock_letting_go`) - one that does not run is locked exclusively, everything
    /// in it with it.
    async fn enumerate(
        &self,
        _: &Kernel,
        running: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        let owned = match running.and_then(|running| running.channel(self.channel)) {
            Some(channel) => owned_by(channel.state(), self.thread).await,
            None => Vec::new(),
        };
        for agent in owned {
            let agent = ActorId::Agent(agent);
            lock_letting_go(locks, running, self.session, agent, None).await?;
        }
        locks.exclusive(Key::Thread(self.session, self.channel, self.thread))
    }

    /// An agent it owns let go already, or deleted already, counts as such: a closing that stopped
    /// half-way, its thread still open, finishes as it is asked again.
    ///
    /// # Errors
    /// As `SessionAt::channel_for`, `require_closing` - asked ahead, with the agents it owns
    /// leaving -, `participant::let_go_from_session`, `AgentManager::delete` and closing it
    /// (`close`).
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<bool, SessionError> {
        let locked = locks.locked(Key::Thread(self.session, self.channel, self.thread))?;
        let Self { context, channel, thread, .. } = self;
        let channel = session.channel_for(kernel, &context, channel, Reaching::Reading).await?;
        let owned = owned_by(channel.state(), thread).await;
        // Asked ahead, so that nobody is let go for a closing that is refused.
        let leaving: Vec<ActorId> = owned.iter().copied().map(ActorId::Agent).collect();
        require_closing(kernel, &channel, &context, thread, &leaving).await?;
        for agent in &owned {
            let leaving = ActorId::Agent(*agent);
            match let_go_from_session(kernel, &session, &context, leaving, Exit::Leaving).await {
                Ok(()) | Err(SessionError::NotAParticipant { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        for agent in owned {
            kernel.agent_manager().delete(&context, agent).await.map_err(Error::from)?;
        }
        close(kernel, &locked, &channel, &context, thread).await
    }
}

/// The agents `thread` owns (issue 598, `Opening::owned`), as the channel's state `state` keeps
/// them, whether it runs or not; none for the line, a thread closed - with them, since the closing
/// deletes them first -, or one the channel never opened.
async fn owned_by(state: &ChannelStateController, thread: ThreadId) -> Vec<AgentId> {
    let owned = |state: &ChannelState| state.opening(thread).map(|o| o.owned.clone());
    state.read(owned).await.unwrap_or_default()
}

/// Whether `thread` of `channel` is open, and may be closed on behalf of `context` once those
/// `leaving` have left it: as the running channel asks it (`ChannelLoop::require_closing`), or as
/// one that does not run asks it of its state and attendance (`channel::require_closing`).
///
/// # Errors
/// As `channel::require_closing`.
async fn require_closing(
    kernel: &Kernel,
    channel: &ChannelAt,
    context: &SecurityContext,
    thread: ThreadId,
    leaving: &[ActorId],
) -> Result<bool, SessionError> {
    let (controller, state) = match channel {
        ChannelAt::Running(running) => {
            return Ok(running.require_closing(context, thread, leaving).await?);
        }
        ChannelAt::Stopped(controller, state) => (controller, state),
    };
    let opening = state.read(|state| state.opening(thread).cloned()).await;
    let attending = state.read(|state| state.attendance().attending()).await;
    let channel = controller.load();
    let access = kernel.access_policy();
    let asking = channel::require_closing(
        access.as_ref(),
        context,
        &channel,
        thread,
        opening.as_ref(),
        leaving,
        &attending,
    );
    Ok(asking.await?)
}

/// Closes `thread` of `channel` on behalf of `context`, for a procedure that holds it, `locked` its
/// proof, asked again with nobody leaving: in a running channel by `run`
/// (`ChannelLoop::close_thread`), in one that does not run recorded at once by its state
/// (`ChannelStateController::close`), taken over with the leaves its history missed recorded
/// (`ChannelAt::stopped`). `false` if it is not open.
///
/// # Errors
/// As `require_closing` and `ChannelLoop::close_thread`; what storing a stopped channel's state
/// reports.
async fn close(
    kernel: &Kernel,
    locked: &Locked<'_>,
    channel: &ChannelAt,
    context: &SecurityContext,
    thread: ThreadId,
) -> Result<bool, SessionError> {
    let (controller, state) = match channel {
        ChannelAt::Running(running) => {
            return Ok(running.close_thread(locked, context, thread).await?);
        }
        ChannelAt::Stopped(controller, state) => (controller, state),
    };
    if !require_closing(kernel, channel, context, thread, &[]).await? {
        return Ok(false);
    }
    let listed = controller.load();
    let line = ThreadId::line(listed.id);
    let announcing = kernel.actor_directory().answering(&listed, context, line).await;
    let closed = state.close(thread, &announcing).await;
    let Some(closed) = closed else { return Ok(false) };
    closed.stored?;
    info!("Thread {} of channel {} is closed by {}", thread, controller.id(), context.caller_id);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{Close, Open};
    use crate::lock::testing::{waits_for, Held};
    use crate::session::channel::testing::{given_from, settled};
    use crate::session::channel::{require_opening, ChannelError, ThreadSpec};
    use crate::session::procedure::follower::SessionFollower;
    use crate::session::procedure::participant::{LetGo, LetGoFromThread};
    use crate::session::{SessionError, SessionLoop};
    use crate::testing::{Script, ScriptedAgent, ScriptedAgents, World};
    use anyhow::Error;
    use caelumora_api::actor::{agent_factory, Actor, Threads};
    use caelumora_api::library::{Library, LibraryBuilder};
    use caelumora_domain::actor::ActorState;
    use caelumora_domain::actor::{ActorEvent, ActorId, Envelope};
    use caelumora_domain::agent::{Agent, PersonalityKind};
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{
        Channel, Circle, Delegation, HistoryAccess, Outcome, ThreadId, ThreadOrigin, Word,
        DELEGATION_LET_GO,
    };
    use caelumora_domain::event::GlobalEvent;
    use caelumora_domain::history::{Attended, Reader};
    use caelumora_domain::lock::Key;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::testing::eventually;
    use caelumora_domain::work::TurnId;
    use caelumora_events::bus::EventSubscription;
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::Duration;

    /// Issue 659: a thread is opened and closed in a session that does not run without starting
    /// it, its opening, its founders' joins and the join of the author of the message it hangs at
    /// recorded at once, as a running channel records them - not where its circle is closed;
    /// refused while anyone takes part in it, and closed with the agent it owns, which is let go
    /// and deleted.
    #[tokio::test]
    async fn a_thread_is_opened_and_closed_in_a_session_that_does_not_run() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let (id, channel, line) = (session.id(), main.id(), ThreadId::line(main.id()));
        let origin = main.at_the_line(world.bob).await;
        drop((session, main));
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let procedures = world.kernel.procedures();
        let not_started = async || !world.kernel.stop_session(&alice, id).await.unwrap();
        let (hers, his) = (ActorId::User(world.alice), ActorId::User(world.bob));
        let owned = ActorId::Agent(helper);

        let spec = ThreadSpec {
            founders: vec![hers, owned],
            owns_founders: true,
            ..ThreadSpec::new(origin)
        };
        let thread = procedures.run(Open::new(&alice, id, channel, spec)).await.expect("opened");
        assert!(not_started().await, "not started to open it");
        let history = world.kernel.history_store();
        let attending = history.attending(channel).await.unwrap();
        let both = BTreeSet::from([line, thread]);
        assert_eq!(attending.get(&hers), Some(&both), "she founds it, in the line still");
        assert_eq!(
            attending.get(&owned),
            Some(&BTreeSet::from([thread])),
            "her agent, there alone"
        );
        assert_eq!(attending.get(&his), Some(&both), "bob drawn in, his message's author");
        let opened = |event: &ActorEvent| matches!(event, ActorEvent::ThreadOpened { .. });
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        assert!(page.await.unwrap().events().any(opened), "its opening recorded");
        let closed_circle = ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(origin) };
        let opening = Open::new(&alice, id, channel, closed_circle);
        let closed_circle = procedures.run(opening).await.expect("opened");
        let attending = history.attending(channel).await.unwrap();
        let drawn = attending.get(&his).is_some_and(|there| there.contains(&closed_circle));
        assert!(!drawn, "bob not drawn into a closed circle");

        let refused = procedures.run(Close::new(&alice, id, channel, thread)).await;
        let refused = refused.expect_err("bob and she take part in it").untyped();
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::ThreadNotEmpty { .. })),
            "{refused}"
        );
        for leaving in [hers, his] {
            let letting_go = LetGoFromThread::removed(&alice, id, channel, thread, leaving);
            procedures.run(letting_go).await.expect("let go from it");
        }
        let closed = procedures.run(Close::new(&alice, id, channel, thread)).await;
        assert!(closed.expect("hers to close"), "closed");
        assert!(not_started().await, "nor to close it");
        let attending = history.attending(channel).await.unwrap();
        assert!(!attending.contains_key(&owned), "the agent it owned let go");
        let agents = &world.kernel.entity_stores().agents;
        assert!(agents.get(&alice, helper).await.is_err(), "and deleted");
        let closed_event = |event: &ActorEvent| matches!(event, ActorEvent::ThreadClosed { .. });
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        assert!(page.await.unwrap().events().any(closed_event), "its closing recorded");
    }

    /// Scripted agents that answer, each taking part in one thread alone.
    #[derive(Debug)]
    struct InOneThread;

    impl Library for InOneThread {
        fn name(&self) -> &'static str {
            "in_one_thread"
        }

        fn register(&self, library: &mut dyn LibraryBuilder) -> anyhow::Result<()> {
            let factory = agent_factory(|runtime, _| async move {
                let answers = Script::Answers("ok".to_string());
                Ok(Box::new(ScriptedAgent::new(runtime, answers)) as Box<dyn Actor>)
            });
            library.register_agent_kind(
                PersonalityKind::Internal,
                &[],
                Default::default(),
                Threads::One,
                factory,
            )
        }
    }

    /// Issue 659: a founder that cannot be taken into the thread in a session that does not run -
    /// one that takes part in one thread alone - takes the opening back, as in a session that runs:
    /// whoever was founded with it leaves it again, its closing is recorded, and the session is
    /// not started.
    #[tokio::test]
    async fn a_founder_refused_in_a_session_that_does_not_run_takes_back_the_opening() {
        let world = World::with(Vec::new(), vec![Arc::new(InOneThread)], |_| Ok(())).await;
        let alice = World::as_user(world.alice);
        let personality = world.personality("solo", Some(world.alice), &[]).await;
        let solo = world.agent("solo", world.alice, &personality).await;
        let session = world.session_of(&[], &[solo], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let (id, channel) = (session.id(), main.id());
        let origin = main.at_the_line(world.alice).await;
        drop((session, main));
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let (hers, solo) = (ActorId::User(world.alice), ActorId::Agent(solo));

        let spec = ThreadSpec { founders: vec![hers, solo], ..ThreadSpec::new(origin) };
        let refused = world.kernel.procedures().run(Open::new(&alice, id, channel, spec)).await;
        let refused = refused.expect_err("solo takes part in one thread alone").untyped();
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::InOneThreadAlone { .. })),
            "{refused}"
        );
        let history = world.kernel.history_store();
        let attending = history.attending(channel).await.unwrap();
        let line = BTreeSet::from([ThreadId::line(channel)]);
        assert_eq!(attending.get(&hers), Some(&line), "she left it again");
        assert_eq!(attending.get(&solo), Some(&line), "solo never came in");
        let page = history.page(channel, &Reader::Channel, Position::START, None, 1000, None);
        let page = page.await.unwrap();
        let opened = page.events().any(|event| matches!(event, ActorEvent::ThreadOpened { .. }));
        let closed = page.events().any(|event| matches!(event, ActorEvent::ThreadClosed { .. }));
        assert!(opened && closed, "opened, and closed again");
        assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
    }

    /// Opening a thread holds the thread it is opened at, so that it is not closed meanwhile;
    /// closing one waits for whoever holds it - letting someone go from it holds it shared, so
    /// that it is closed only once they have left, and letting go waits for a closing.
    #[tokio::test]
    async fn opening_and_closing_a_thread_hold_it_and_letting_go_holds_it_too() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        let line = ThreadId::line(main);
        let at_the_line = session.channels()[0].at_the_line(world.alice).await;

        let held = Held::key(&executor, Key::Thread(id, main, line), true).await;
        // Its circle closed, so that nobody is drawn in and it is closed as it was opened.
        let spec = ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(at_the_line) };
        let opening = Open::new(&alice, id, main, spec);
        let thread = waits_for(held, &executor, opening).await.expect("opened once it is let go");

        let held = Held::key(&executor, Key::Thread(id, main, thread), false).await;
        let closing = Close::new(&alice, id, main, thread);
        assert!(waits_for(held, &executor, closing).await.unwrap(), "closed once it is let go");

        let held = Held::key(&executor, Key::Thread(id, main, line), true).await;
        let bob = ActorId::User(world.bob);
        let removing = LetGo::removed(&alice, id, bob, Some(main));
        waits_for(held, &executor, removing).await.expect("let go once its thread is let go");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    fn channel_error(error: &Error) -> Option<&ChannelError> {
        error.downcast_ref::<ChannelError>()
    }

    /// Issue 594: a group handle a sub-agent says in its thread, whose circle is closed, addresses
    /// who takes part there but itself - another agent, a founder - and not alice or bob, who take
    /// part in the line.
    #[tokio::test]
    async fn a_sub_agents_group_handle_addresses_nobody_outside_its_thread() {
        let answering = ScriptedAgents(Script::Answers("@all, found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let other = ActorId::Agent(world.agent("other", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper, other],
            ..ThreadSpec::new(main.at_the_line(world.alice).await)
        };
        let thread = session.open_thread(&alice, main.id(), spec).await.expect("opened");

        main.delegate(
            &alice,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        let said = |e: &Envelope| match &e.event {
            ActorEvent::CompleteMessageGenerated(message) if message.sender_id == helper => {
                Some(message.clone())
            }
            _ => None,
        };
        let entries = main.history_once(|entries| entries.iter().any(|e| said(e).is_some())).await;
        let answer = entries.iter().find_map(said).expect("found above");
        assert_eq!(answer.addressees, [other], "who takes part in the thread, not alice or bob");
    }

    /// Issue 621: a delegation is announced once, in the giver's name, before the brief its
    /// delegate gives - not again for a further brief into the thread.
    #[tokio::test]
    async fn a_delegation_is_announced_once_before_its_first_brief() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let hers = ActorId::User(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            ..ThreadSpec::new(main.at_the_line(world.alice).await)
        };
        let thread = session.open_thread(&alice, main.id(), spec).await.expect("opened");

        let given_to = |to: ActorId| {
            move |e: &Envelope| {
                matches!(
                    &e.event,
                    ActorEvent::GivenToRead { recipient, .. } if *recipient == to
                )
            }
        };
        main.delegate(
            &alice,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        main.history_once(|entries| entries.iter().any(given_to(hers))).await;
        main.delegate(
            &alice,
            thread,
            helper,
            "and this".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("again");
        let answered = |entries: &[Envelope]| entries.iter().filter(|e| given_to(hers)(e)).count();
        let entries = main.history_once(|entries| answered(entries) == 2).await;
        let delegated = |e: &Envelope| match &e.event {
            ActorEvent::ThreadDelegated { thread, recipient, recipient_name } => {
                Some((*thread, *recipient, recipient_name.clone(), e.context.sender_id))
            }
            _ => None,
        };
        let announced: Vec<_> = entries.iter().filter_map(delegated).collect();
        assert_eq!(announced, [(thread, helper, "helper".to_string(), hers)], "once, by alice");
        let at = entries.iter().position(|e| delegated(e).is_some()).expect("found above");
        let brief = entries.iter().position(given_to(helper)).expect("a brief given to the helper");
        assert!(at < brief, "announced before the brief");
    }

    /// Issue 598: a thread that owns the agents it is founded with is closed with them - each let
    /// go from the session, deleted, and the thread closed last -, one let go already too; closing
    /// it again finds it closed and fails in nothing; one of a session that does not run starts it
    /// and closes it so too; an agent a thread does not own is let go and kept; and no thread owns
    /// an agent that takes part in the session already.
    #[tokio::test]
    async fn a_thread_is_closed_with_the_agents_it_owns() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let mut agents = Vec::new();
        for name in ["helper", "left", "stopped", "kept"] {
            agents.push(world.agent(name, world.alice, &personality).await);
        }
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, main) = (session.id(), Arc::clone(&session.channels()[0]));
        let mut threads = Vec::new();
        for (at, agent) in agents.iter().enumerate() {
            let spec = ThreadSpec {
                circle: Circle::Closed,
                founders: vec![ActorId::Agent(*agent)],
                owns_founders: at < 3,
                ..ThreadSpec::new(main.at_the_line(world.alice).await)
            };
            threads.push(session.open_thread(&alice, main.id(), spec).await.expect("opened"));
        }
        // In the session, though in no channel: only what a thread may own stops it.
        let elsewhere = ActorId::Agent(world.agent("elsewhere", world.alice, &personality).await);
        session.add_participant(&alice, elsewhere, None).await.expect("taken into the session");
        let owning = ThreadSpec {
            founders: vec![elsewhere],
            owns_founders: true,
            ..ThreadSpec::new(main.at_the_line(world.alice).await)
        };
        let refused = session.open_thread(&alice, main.id(), owning).await.unwrap_err();
        assert!(
            matches!(
                refused.downcast_ref::<SessionError>(),
                Some(SessionError::AlreadyParticipant { .. })
            ),
            "an agent in the session already is owned by no thread: {refused}"
        );
        let store = world.entity_store::<Agent>();
        let deleted = |agent| {
            let (store, alice) = (Arc::clone(&store), alice.clone());
            async move { store.get_deleted(&alice, agent).await.is_ok() }
        };

        assert!(main.close_thread_by_procedure(&alice, threads[0]).await.unwrap(), "closed");
        assert!(!main.participant_ids().contains(&ActorId::Agent(agents[0])), "its agent let go");
        assert!(deleted(agents[0]).await, "and deleted");
        let again = main.close_thread_by_procedure(&alice, threads[0]).await;
        assert!(!again.expect("fails in nothing"), "closed already");

        session.remove_participant(&alice, ActorId::Agent(agents[1])).await.expect("let go");
        assert!(main.close_thread_by_procedure(&alice, threads[1]).await.unwrap(), "closed");
        assert!(deleted(agents[1]).await, "an agent it owns let go before is deleted too");

        session.remove_participant(&alice, ActorId::Agent(agents[3])).await.expect("let go");
        assert!(main.close_thread_by_procedure(&alice, threads[3]).await.unwrap(), "closed");
        assert!(!deleted(agents[3]).await, "an agent it does not own is kept");

        world.kernel.stop_session(&alice, id).await.unwrap();
        let closing = Close::new(&alice, id, main.id(), threads[2]);
        assert!(world.kernel.procedures().run(closing).await.unwrap(), "started and closed");
        assert!(deleted(agents[2]).await, "its agent deleted");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issue 591: a brief whose answer its recipient's turn deferred comes back as an answer that
    /// follows, the brief kept open and no word due, and then as what the turn answered later -
    /// each told as what came of it (issue 690), the channel admitting both: the recipient sends
    /// its deferred turn's end and its answer back to back, and the delegate, kept in step with
    /// the deferral before it is delivered anything after it, tells that the answer follows
    /// before it gives the answer back.
    #[tokio::test]
    async fn a_deferred_answer_comes_back_after_its_giver_was_told_that_it_follows() {
        let deferring = ScriptedAgents(Script::Defers("found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(deferring)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let hers = ActorId::User(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("alice opens a thread with her agent");

        main.delegate(
            &alice,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        let back = |e: &Envelope| match &e.event {
            ActorEvent::GivenToRead { recipient, message, back: Some(back) }
                if *recipient == hers && message.sender_id == helper =>
            {
                Some((message.content.clone()?, back.outcome))
            }
            _ => None,
        };
        let entries =
            main.history_once(|entries| entries.iter().filter_map(back).count() == 2).await;
        let given_back: Vec<(String, Outcome)> = entries.iter().filter_map(back).collect();
        let follows = "It is still working on it; its answer is given to you once it is done.";
        let expected =
            [(follows.to_string(), Outcome::Deferred), ("found it".to_string(), Outcome::Answered)];
        assert_eq!(given_back, expected, "that it follows, then the answer");
        let held = main.delegation(thread).await.expect("delegated into");
        assert!(held.briefs.is_empty(), "its brief answered");
        assert!(matches!(held.word, Word::Due { .. }), "alice's word due on the answer alone");
        session.remove_participant(&alice, helper).await.expect("let go");
    }

    /// Issue 557: what is delegated into a thread its delegate gives the recipient to read there,
    /// and what the recipient answers comes back to the giver where the thread was opened; a
    /// thread delegated into takes no other giver, a brief no recipient outside the thread; and
    /// the delegate goes with its thread, which it keeps open no longer than its recipient.
    #[tokio::test]
    async fn what_is_delegated_comes_back_to_its_giver_and_its_delegate_goes_with_the_thread() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let hers = ActorId::User(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("alice opens a thread with her agent");

        let line = ThreadId::line(main.id());
        let delegating = |by, into, to, brief: &str| {
            main.delegate(by, into, to, brief.to_string(), given_from(line), None)
        };
        delegating(&alice, thread, helper, "look it up").await.expect("delegated");
        let back = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == hers && message.sender_id == helper
            )
        };
        let entries = main.history_once(|entries| entries.iter().any(back)).await;
        let briefed = entries.iter().position(|e| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == helper && message.content.as_deref() == Some("look it up")
            )
        });
        let answered = entries.iter().position(|e| {
            matches!(
                &e.event,
                ActorEvent::CompleteMessageGenerated(message) if message.sender_id == helper
            )
        });
        let given_back = entries.iter().position(back);
        assert!(
            briefed.is_some() && briefed < answered && answered < given_back,
            "the brief given, answered, and the answer given back: {entries:?}"
        );
        let Some(ActorEvent::GivenToRead { message, .. }) = given_back.map(|at| &entries[at].event)
        else {
            unreachable!("found above")
        };
        assert_eq!(message.content.as_deref(), Some("found it"), "what the turn said");
        let held = main.delegation(thread).await.expect("delegated into");
        assert_eq!((held.giver, held.recipient), (hers, helper), "by alice, to her agent");
        assert!(held.briefs.is_empty(), "its brief answered");
        let delegate = ActorId::Delegate(thread);
        assert!(main.actor(delegate).is_some(), "its delegate runs");
        assert!(!main.participant_ids().contains(&delegate), "and takes no part in the channel");
        assert!(main.mentions().lookup("delegate").is_empty(), "nor can it be mentioned");

        let bob = World::as_user(world.bob);
        let refused = delegating(&bob, thread, helper, "mine").await.unwrap_err();
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::DelegatedOtherwise { .. })),
            "by another giver: {refused}"
        );
        let his = ActorId::User(world.bob);
        let refused = delegating(&alice, thread, his, "yours").await.unwrap_err();
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::NotInThread { .. })),
            "to one outside the thread: {refused}"
        );
        let refused = delegating(&alice, line, hers, "here").await.unwrap_err();
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::ThreadNotOpen { .. })),
            "into the line, which nobody opened: {refused}"
        );

        session.remove_participant(&alice, helper).await.expect("let go");
        assert!(
            main.close_thread_by_procedure(&alice, thread).await.expect("closed"),
            "its delegate with it"
        );
        main.history_once(|entries| {
            entries.iter().any(
                |e| matches!(&e.event, ActorEvent::ThreadClosed { thread: t, .. } if *t == thread),
            )
        })
        .await;
        assert!(main.actor(ActorId::Delegate(thread)).is_none(), "which is gone");
        assert!(main.delegation(thread).await.is_none(), "with what was delegated");
        assert!(main.delegation(line).await.is_none(), "and nothing is delegated into the line");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 557: what came of a brief that cannot reach its giver - gone from where the thread was
    /// opened - is dropped with the brief, and the brief that waited behind it is given.
    #[tokio::test]
    async fn a_brief_whose_giver_left_is_dropped_and_the_next_one_given() {
        let hanging = ScriptedAgents(Script::Hangs);
        let world = World::with(Vec::new(), vec![Arc::new(hanging)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("opened");
        let briefed = |text: &'static str| {
            move |e: &Envelope| {
                matches!(
                    &e.event,
                    ActorEvent::GivenToRead { recipient, message, .. }
                        if *recipient == helper && message.content.as_deref() == Some(text)
                )
            }
        };
        main.delegate(
            &bob,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        main.delegate(
            &bob,
            thread,
            helper,
            "and this".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("waits");
        main.history_once(|entries| entries.iter().any(briefed("look it up"))).await;

        session.leave(&bob, ActorId::User(world.bob)).await.expect("bob leaves");
        main.cancel_actor(&alice, helper).await.expect("its turn ends without an answer");
        let entries = main.history_once(|entries| entries.iter().any(briefed("and this"))).await;
        assert!(
            entries.iter().any(|e| matches!(&e.event, ActorEvent::EventRejected { .. })),
            "what came of the first could not reach bob: {entries:?}"
        );
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 690: a thread is given briefs from the thread it was opened at alone, where what comes
    /// of them is given back - from another, refused before anything is recorded.
    #[tokio::test]
    async fn a_thread_is_given_briefs_from_where_it_was_opened_alone() {
        let hanging = ScriptedAgents(Script::Hangs);
        let world = World::with(Vec::new(), vec![Arc::new(hanging)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let lead = world.agent("lead", world.alice, &personality).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[lead], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            ..ThreadSpec::new(main.at_the_line(world.alice).await)
        };
        let thread = session.open_thread(&alice, main.id(), spec).await.expect("opened");
        let brief = |text: &str, from| {
            main.delegate(&alice, thread, helper, text.to_string(), given_from(from), None)
        };

        for elsewhere in [thread, ThreadId::new()] {
            let refused = brief("from here", elsewhere).await.unwrap_err();
            assert!(
                matches!(channel_error(&refused), Some(ChannelError::NotWhereOpened { .. })),
                "{refused:#}"
            );
        }
        assert!(main.delegation(thread).await.is_none(), "nothing delegated");
        brief("look it up", ThreadId::line(main.id())).await.expect("from where it was opened");
        assert!(main.delegation(thread).await.is_some(), "delegated");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 616: a turn gives a thread one brief - a second from the turn that gave the last is
    /// refused, one of a later turn waits behind it -, and a brief no turn gives is never refused;
    /// of two of one turn issued together, one is taken.
    #[tokio::test]
    async fn a_turn_gives_a_thread_one_brief() {
        let hanging = ScriptedAgents(Script::Hangs);
        let world = World::with(Vec::new(), vec![Arc::new(hanging)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let lead = world.agent("lead", world.alice, &personality).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[lead], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            ..ThreadSpec::new(main.at_the_line(world.alice).await)
        };
        let thread = session.open_thread(&alice, main.id(), spec).await.expect("opened");
        let brief = |text: &str, turn| {
            main.delegate(
                &alice,
                thread,
                helper,
                text.to_string(),
                given_from(ThreadId::line(main.id())),
                turn,
            )
        };
        let first = Some(TurnId::new());

        brief("look it up", first).await.expect("delegated");
        let refused = brief("are you done?", first).await.unwrap_err();
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::BriefedInTurn { .. })),
            "{refused:#}"
        );
        brief("and this", Some(TurnId::new())).await.expect("a later turn's waits");
        brief("and that", None).await.expect("one no turn gives");
        brief("and more", None).await.expect("is never refused");
        let delegation = main.delegation(thread).await.expect("delegated");
        let briefs: Vec<_> =
            delegation.briefs.iter().map(|brief| brief.message.content.as_deref()).collect();
        let waiting = [Some("look it up"), Some("and this"), Some("and that"), Some("and more")];
        assert_eq!(briefs, waiting, "behind each other, the refused one not among them");

        // Two briefs of one turn issued together: one is taken, the other refused.
        let at_once = Some(TurnId::new());
        let (one, two) = tokio::join!(brief("one", at_once), brief("two", at_once));
        one.expect("the first recorded is taken");
        let refused = two.unwrap_err();
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::BriefedInTurn { .. })),
            "the other refused: {refused:#}"
        );
        let delegation = main.delegation(thread).await.expect("delegated");
        assert_eq!(delegation.briefs.len(), 5, "the first of them alone taken");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 557: a thread is cancelled on its own - the turns in it end, those of the line go on -
    /// and stays quiet - a brief into it refused, those that waited given back as not asked - until
    /// it is woken: by waking it or its agent, not by what is said in the line. A cancel of the
    /// channel reaches every thread; a thread the channel has not is neither cancelled nor woken.
    #[tokio::test]
    async fn a_thread_is_cancelled_and_woken_on_its_own() {
        let hanging = ScriptedAgents(Script::Hangs);
        let world = World::with(Vec::new(), vec![Arc::new(hanging)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let lead = world.agent("lead", world.alice, &personality).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let hers = ActorId::User(world.alice);
        let session = world.session_of(&[], &[lead], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let lead = ActorId::Agent(lead);
        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("opened");
        main.delegate(
            &alice,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        main.delegate(
            &alice,
            thread,
            helper,
            "and this".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("waits");
        let says = async |text: &str| {
            let user = main.user_actor(world.alice).expect("alice runs");
            user.send_message(None, Some(text.to_string()), None, Vec::new()).await.expect("said");
        };
        says("@lead, are you there?").await;
        for working in [helper, lead] {
            settled(&main.actor(working).expect("runs"), ActorState::Planning).await;
        }

        main.cancel(&alice, Some(thread)).await.expect("cancelled");
        let ended = |actor: ActorId| {
            move |e: &Envelope| {
                matches!(
                    &e.event,
                    ActorEvent::TurnFinished { .. } if e.context.sender_id == actor
                )
            }
        };
        let not_asked = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == hers
                        && message.content.as_deref() == Some("It could not be asked.")
            )
        };
        let entries = main.history_once(|entries| entries.iter().any(not_asked)).await;
        assert!(entries.iter().any(ended(helper)), "its turn ended: {entries:?}");
        assert!(!entries.iter().any(ended(lead)), "the line's goes on: {entries:?}");
        let quiet = |refused: &Error| {
            matches!(channel_error(refused), Some(ChannelError::ThreadQuiet { .. }))
        };
        let brief = || {
            main.delegate(
                &alice,
                thread,
                helper,
                "more".to_string(),
                given_from(ThreadId::line(main.id())),
                None,
            )
        };
        assert!(quiet(&brief().await.unwrap_err()), "a brief into it is refused");
        says("still there?").await;
        assert!(quiet(&brief().await.unwrap_err()), "what is said in the line wakes it not");

        main.wakeup_actor(&alice, helper).await.expect("its agent woken");
        brief().await.expect("which ends the quiet of its thread");
        main.cancel(&alice, None).await.expect("the whole channel cancelled");
        main.history_once(|entries| entries.iter().any(ended(lead))).await;
        assert!(quiet(&brief().await.unwrap_err()), "every thread with it");
        main.wakeup(&alice, Some(thread)).await.expect("woken");
        brief().await.expect("taken once it is woken");

        let elsewhere = Some(ThreadId::new());
        let not_open = |refused: Error| {
            matches!(channel_error(&refused), Some(ChannelError::ThreadNotOpen { .. }))
        };
        assert!(not_open(main.cancel(&alice, elsewhere).await.unwrap_err()), "no such thread");
        assert!(not_open(main.wakeup(&alice, elsewhere).await.unwrap_err()), "to wake either");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Bob's thread, owning his agent, delegated into by him and answered, and the session; then
    /// bob leaves it, which lets the delegation go (issue 598). The thread, his agent, and whether
    /// the channel announced it as it recorded his leave.
    async fn left_by_its_giver(world: &World) -> (Arc<SessionLoop>, ThreadId, ActorId, bool) {
        let personality = world.personality("helper", Some(world.bob), &[]).await;
        let helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &personality).await);
        let bob = World::as_user(world.bob);
        let his = ActorId::User(world.bob);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let origin = main.at_the_line(world.bob).await;
        let owning = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            owns_founders: true,
            ..ThreadSpec::new(origin)
        };
        let thread = session.open_thread(&bob, main.id(), owning).await.expect("opened");
        main.delegate(
            &bob,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        let back = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, .. } if *recipient == his
            )
        };
        main.history_once(|entries| entries.iter().any(back)).await;
        let due = main.delegation(thread).await.is_some_and(|held| !held.is_let_go());
        assert!(due, "its word due");

        let mut events = world.kernel.event_bus().subscribe_all();
        session.leave(&bob, his).await.expect("bob leaves");
        (session, thread, helper, announced(&mut events, thread).await)
    }

    /// Whether `events` announce the delegation into `thread` let go (issue 598).
    async fn announced(events: &mut EventSubscription, thread: ThreadId) -> bool {
        events.drain().await.iter().any(|event| {
            event.about::<Channel>().and_then(|(_, change)| change.data(DELEGATION_LET_GO))
                == Some(thread)
        })
    }

    /// Issue 598: a giver leaving lets go its delegation into a thread that owns its recipient -
    /// where nothing comes back to it any more -, announced as the channel records the leave; the
    /// session follower closes the thread with the agent it owns, in the system's name.
    #[tokio::test]
    async fn a_giver_leaving_lets_its_delegation_go_and_the_follower_closes_its_thread() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let (session, thread, helper, announced) = left_by_its_giver(&world).await;
        assert!(announced, "announced as it was recorded");
        let main = Arc::clone(&session.channels()[0]);
        let closed = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ThreadClosed { thread: t, .. } if *t == thread
            )
        };
        main.history_once(|entries| entries.iter().any(closed)).await;
        assert!(!main.channel().lists(helper), "its agent let go");
        let agent = helper.as_agent_id().expect("an agent");
        let agents = world.entity_store::<Agent>();
        assert!(agents.get_deleted(&World::system(), agent).await.is_ok(), "and deleted");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// Issues 598, 659: a delegation let go and not closed yet - nobody followed it - is announced
    /// again as its channel starts again, and closed with the agent it owns as its session starts,
    /// which the follower could not follow while the session ran nowhere yet.
    #[tokio::test]
    async fn a_delegation_let_go_is_closed_as_its_session_starts_again() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world =
            World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await.unfollowed();
        let (session, thread, helper, _) = left_by_its_giver(&world).await;
        let alice = World::as_user(world.alice);
        let main = Arc::clone(&session.channels()[0]);
        let let_go = main.delegation(thread).await.as_ref().is_some_and(Delegation::is_let_go);
        assert!(let_go, "let go, not closed: nobody follows");

        let mut events = world.kernel.event_bus().subscribe_all();
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        assert!(announced(&mut events, thread).await, "announced again");
        let main = Arc::clone(&session.channels()[0]);
        let closed = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ThreadClosed { thread: t, .. } if *t == thread
            )
        };
        main.history_once(|entries| entries.iter().any(closed)).await;
        assert!(!main.channel().lists(helper), "its agent let go");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 598: a follower that lost events closes every thread of the running sessions whose
    /// delegation was let go - here one let go before it followed anything.
    #[tokio::test]
    async fn a_follower_that_lost_events_closes_what_was_let_go() {
        let answering = ScriptedAgents(Script::Answers("found it".to_string()));
        let world =
            World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await.unfollowed();
        let (session, thread, helper, _) = left_by_its_giver(&world).await;
        let main = Arc::clone(&session.channels()[0]);

        let _followed = SessionFollower::spawn(&world.kernel);
        let agent = helper.as_agent_id().expect("an agent");
        world.kernel.event_bus().publish_past_capacity(&GlobalEvent::created::<Agent>(&agent));
        let closed = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ThreadClosed { thread: t, .. } if *t == thread
            )
        };
        main.history_once(|entries| entries.iter().any(closed)).await;
        assert!(!main.channel().lists(helper), "its agent let go");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// Issue 557: a delegation is kept with the channel's state: started again, the channel starts
    /// its delegate, which gives its brief not again, and brings back what comes of it - here, that
    /// its recipient left.
    #[tokio::test]
    async fn a_delegate_carries_on_after_a_restart() {
        let hanging = ScriptedAgents(Script::Hangs);
        let world = World::with(Vec::new(), vec![Arc::new(hanging)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let hers = ActorId::User(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("opened");
        main.delegate(
            &alice,
            thread,
            helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        let briefed = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, .. } if *recipient == helper
            )
        };
        main.history_once(|entries| entries.iter().any(briefed)).await;

        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);
        session.remove_participant(&alice, helper).await.expect("let go");
        let back = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == hers
                        && message.content.as_deref() == Some("It left before it answered.")
            )
        };
        let entries = main.history_once(|entries| entries.iter().any(back)).await;
        assert_eq!(entries.iter().filter(|e| briefed(e)).count(), 1, "given once: {entries:?}");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 557: a thread is opened with its founders new to the channel taking part in it alone -
    /// taken into the session and the channel, its opening recorded before their joins -, is there
    /// again with them after a restart, and is closed once they were let go.
    #[tokio::test]
    async fn a_thread_is_opened_with_its_founders_and_closed_once_they_are_let_go() {
        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);

        let thread = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("alice opens a thread with her agent");
        assert!(session.session().takes_part(helper), "taken into the session");
        assert!(main.channel().lists(helper), "and into the channel");
        let joined = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ParticipantJoined { participant, .. } if *participant == helper
            )
        };
        let entries = main.history_once(|entries| entries.iter().any(joined)).await;
        let opened = entries.iter().position(
            |e| matches!(&e.event, ActorEvent::ThreadOpened { thread: t, .. } if *t == thread),
        );
        let joined = entries.iter().position(joined);
        assert!(opened.is_some() && opened < joined, "opened, then joined: {entries:?}");
        assert_eq!(
            main.attendance(helper).await.last().map(|at| at.thread),
            Some(thread),
            "it takes part in the thread"
        );

        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);
        let origin = ThreadOrigin { thread, message: MessageId::new() };
        let access = world.kernel.access_policy();
        let open = main.is_open(origin.thread);
        let document = main.channel();
        let opening = require_opening(access.as_ref(), &alice, &document, origin, open);
        opening.await.expect("open again after the restart, a person branches there too");
        let refused =
            main.close_thread_by_procedure(&alice, thread).await.expect_err("it takes part in it");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::ThreadNotEmpty { .. })),
            "open again after the restart, with its founder in it: {refused}"
        );

        session.remove_participant(&alice, helper).await.expect("let go");
        assert!(
            main.close_thread_by_procedure(&alice, thread).await.expect("closed"),
            "by whoever opened it"
        );
        let closed = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ThreadClosed { thread: t, .. } if *t == thread
            )
        };
        let entries = main.history_once(|entries| entries.iter().any(closed)).await;
        let left = entries.iter().position(|e| {
            matches!(
                &e.event,
                ActorEvent::ParticipantLeft { participant, .. } if *participant == helper
            )
        });
        let closed = entries.iter().position(closed);
        assert!(left.is_some() && left < closed, "closed once it has left: {entries:?}");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);
        assert!(!main.close_thread_by_procedure(&alice, thread).await.unwrap(), "closed for good");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 557: a founder is whom the opener acts for, or their own agent, and new to the
    /// channel; one refused takes back those taken into the session before it. A person opens a
    /// thread at an open thread, the line or another (issue 649), at a message said there.
    #[tokio::test]
    async fn a_thread_is_founded_by_the_openers_own_who_take_no_part_in_the_channel_yet() {
        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let carol = ActorId::User(world.carol);

        let refused = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper, carol],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect_err("carol is not alice's own");
        assert!(
            matches!(refused.downcast_ref::<StoreError>(), Some(StoreError::PermissionDenied(_))),
            "{refused}"
        );
        assert!(
            !session.session().takes_part(helper) && !session.session().takes_part(carol),
            "nobody stays taken in"
        );

        let elsewhere = ThreadOrigin { thread: ThreadId::new(), message: MessageId::new() };
        let refused = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper],
                    ..ThreadSpec::new(elsewhere)
                },
            )
            .await
            .expect_err("no thread open there");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::ThreadNotOpen { .. })),
            "{refused}"
        );
        assert!(!session.session().takes_part(helper), "nothing taken in");

        // Issue 595: of a person, the message it hangs at is to be said where it is to hang - not
        // in another thread, nor not at all. Of an agent it is not asked: the sub-agents' tests
        // open threads at calls whose messages may still be on their way.
        let line = ThreadId::line(main.id());
        // She is drawn in as the author of the message it hangs at.
        let at = main.at_the_line(world.alice).await;
        let aside =
            session.open_thread(&alice, main.id(), ThreadSpec::new(at)).await.expect("opened");
        let said_aside = main.said_by(world.alice, aside).await;
        for message in [said_aside, MessageId::new()] {
            let origin = ThreadOrigin { thread: line, message };
            let refused = session.open_thread(&alice, main.id(), ThreadSpec::new(origin)).await;
            let refused = refused.expect_err("not said in the line");
            assert!(
                matches!(channel_error(&refused), Some(ChannelError::MessageNotFound { .. })),
                "{refused}"
            );
        }
        // Issue 649: a person branches at another thread as an agent does, at a message said there.
        let said_in_line = main.said_by(world.alice, line).await;
        let origin = ThreadOrigin { thread: aside, message: said_in_line };
        let refused = session.open_thread(&alice, main.id(), ThreadSpec::new(origin)).await;
        let refused = refused.expect_err("not said in the thread aside");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::MessageNotFound { .. })),
            "{refused}"
        );
        let origin = ThreadOrigin { thread: aside, message: said_aside };
        let deeper = session.open_thread(&alice, main.id(), ThreadSpec::new(origin)).await;
        let deeper = deeper.expect("a person opens a thread at the thread aside");
        assert_eq!(main.origin_of(deeper), Some(origin), "hanging at the message aside");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issues 595, 649: a person branches at another thread only as far as their view of the
    /// history reaches - a message said in one before they were taken in without its history is
    /// not found, one said in another after it is.
    #[tokio::test]
    async fn a_person_branches_only_at_what_their_view_of_the_history_reaches() {
        let world = World::new().await;
        let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let at = main.at_the_line(world.alice).await;
        let aside =
            session.open_thread(&alice, main.id(), ThreadSpec::new(at)).await.expect("opened");
        let before = main.said_by(world.alice, aside).await;
        let his = ActorId::User(world.bob);
        main.add_participant(&alice, his, HistoryAccess::None).await.expect("taken in");

        let origin = ThreadOrigin { thread: aside, message: before };
        let refused = session.open_thread(&bob, main.id(), ThreadSpec::new(origin)).await;
        let refused = refused.expect_err("said before he was taken in");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::MessageNotFound { .. })),
            "{refused}"
        );
        // Another thread, since what she says in one is found by its words.
        let further =
            session.open_thread(&alice, main.id(), ThreadSpec::new(at)).await.expect("opened");
        let after = main.said_by(world.alice, further).await;
        let origin = ThreadOrigin { thread: further, message: after };
        session
            .open_thread(&bob, main.id(), ThreadSpec::new(origin))
            .await
            .expect("said after he was taken in, in a thread he takes no part in");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 602: a founder who takes part in the channel takes part in the thread as well; who
    /// takes part in the channel is taken into a further thread and let go from it alone, each
    /// announced in that thread, which their attendance follows; refused where they take part
    /// already, from the last thread they take part in, and into a thread whose circle is closed.
    #[tokio::test]
    async fn a_participant_is_taken_into_a_further_thread_and_let_go_from_it_alone() {
        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let (hers, bob) = (ActorId::User(world.alice), ActorId::User(world.bob));
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let (id, line) = (main.id(), ThreadId::line(main.id()));
        let thread = session
            .open_thread(
                &alice,
                id,
                ThreadSpec {
                    founders: vec![hers],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect("alice, who takes part in the channel, founds a thread");
        let both = BTreeSet::from([line, thread]);
        assert_eq!(main.threads_taken_part_in(hers).await, both, "in the line and the thread");

        session.take_into_thread(&alice, id, thread, bob).await.expect("bob taken in");
        assert_eq!(main.threads_taken_part_in(bob).await, both, "bob too");
        let attending = |attended: Vec<Attended>| -> BTreeSet<ThreadId> {
            attended.iter().filter(|at| at.range.end == Position::MAX).map(|at| at.thread).collect()
        };
        assert_eq!(attending(main.attendance(bob).await), both, "attending both");
        let refused = session.take_into_thread(&alice, id, thread, bob).await.expect_err("twice");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::AlreadyInThread { .. })),
            "{refused}"
        );
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
        let main = Arc::clone(&session.channels()[0]);
        assert_eq!(main.threads_taken_part_in(bob).await, both, "both again after a restart");

        session.let_go_from_thread(&alice, id, thread, bob).await.expect("bob let go");
        assert_eq!(main.threads_taken_part_in(bob).await, BTreeSet::from([line]), "the line");
        assert_eq!(attending(main.attendance(bob).await), BTreeSet::from([line]), "attending it");
        assert!(main.channel().lists(bob), "still in the channel");
        let refused = session.let_go_from_thread(&alice, id, line, bob).await.expect_err("last");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::LastThread { .. })),
            "{refused}"
        );

        let closed = session.open_thread(
            &alice,
            id,
            ThreadSpec {
                circle: Circle::Closed,
                founders: vec![helper],
                ..ThreadSpec::new(main.at_the_line(world.alice).await)
            },
        );
        let delegated = closed.await.expect("alice opens a closed one");
        let brief = "look it up".to_string();
        main.delegate(
            &alice,
            delegated,
            helper,
            brief,
            given_from(ThreadId::line(main.id())),
            None,
        )
        .await
        .expect("delegated");
        let refused = session.take_into_thread(&alice, id, delegated, bob).await;
        let refused = refused.expect_err("a closed circle");
        assert!(
            matches!(channel_error(&refused), Some(ChannelError::ClosedCircle { .. })),
            "{refused}"
        );

        // Let go from it while the session does not run (issue 659): recorded at once, nothing
        // started for it.
        session.take_into_thread(&alice, id, thread, bob).await.expect("bob taken in again");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let leaving = LetGoFromThread::removed(&alice, session.id(), id, thread, bob);
        world.kernel.procedures().run(leaving).await.expect("let go, not started");
        let not_started = !world.kernel.stop_session(&alice, session.id()).await.unwrap();
        assert!(not_started, "the session not started for it");
        let attending = world.kernel.history_store().attending(id).await.unwrap();
        assert_eq!(attending.get(&bob), Some(&BTreeSet::from([line])), "attending the line alone");
    }

    /// Issue 602: a thread opened at a message takes the message's author in, one who takes part in
    /// the channel - so that whoever opened it asks its author there -, but not whoever opened it,
    /// who said nothing there yet; and nobody where its circle is closed.
    #[tokio::test]
    async fn a_thread_opened_at_a_message_takes_its_author_in_unless_its_circle_is_closed() {
        let world = World::with(Vec::new(), Vec::new(), |_| Ok(())).await;
        let alice = World::as_user(world.alice);
        let (hers, bob) = (ActorId::User(world.alice), ActorId::User(world.bob));
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let his = main.user_actor(world.bob).expect("bob's actor");
        his.send_message(None, Some("look".to_string()), None, Vec::new()).await.expect("said");
        let look = async || {
            let said = main.history().await;
            said.iter().find(|m| m.content.as_deref() == Some("look")).map(|m| m.id)
        };
        let message = eventually(Duration::from_secs(5), "recorded", look).await;
        let at_his = ThreadOrigin { thread: ThreadId::line(main.id()), message };

        let thread =
            session.open_thread(&alice, main.id(), ThreadSpec::new(at_his)).await.expect("opened");
        assert!(main.threads_taken_part_in(bob).await.contains(&thread), "its message's author");
        assert!(!main.threads_taken_part_in(hers).await.contains(&thread), "not who opened it");
        let joined = main.attendance(bob).await.iter().any(|at| at.thread == thread);
        assert!(joined, "his join announced there");

        let closed = session.open_thread(
            &alice,
            main.id(),
            ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(at_his) },
        );
        let closed = closed.await.expect("opened");
        assert!(!main.threads_taken_part_in(bob).await.contains(&closed), "not into a closed one");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 602: who takes part in closed circles alone - an agent founding a thread delegated
    /// into, new to the channel - is not drawn into another thread by a mention; whoever mentioned
    /// it is told so, in the system's name, alone.
    #[tokio::test]
    async fn one_in_closed_circles_alone_is_not_drawn_in_and_who_mentioned_them_is_told() {
        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let at_the_line = main.at_the_line(world.alice).await;
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![helper],
            ..ThreadSpec::new(at_the_line)
        };
        let closed = session.open_thread(&alice, main.id(), spec).await.expect("opened");
        assert_eq!(
            main.threads_taken_part_in(helper).await,
            BTreeSet::from([closed]),
            "in it alone"
        );

        let hers = main.user_actor(world.alice).expect("her actor");
        let word = Some("@helper, are you there?".to_string());
        hers.send_message(None, word, None, Vec::new()).await.expect("sent");
        let told = |entry: &Envelope| match &entry.event {
            ActorEvent::NotDrawnIn { mentioned, .. } => *mentioned == [helper],
            _ => false,
        };
        let entries = main.history_once(|entries| entries.iter().any(told)).await;
        assert!(entries.iter().any(told), "she is told");
        assert_eq!(
            main.threads_taken_part_in(helper).await,
            BTreeSet::from([closed]),
            "not drawn into the line"
        );
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Scripted agents that answer, but the one named "broken", which cannot start.
    #[derive(Debug)]
    struct OneBroken;

    impl Library for OneBroken {
        fn name(&self) -> &'static str {
            "one_broken"
        }

        fn register(&self, library: &mut dyn LibraryBuilder) -> anyhow::Result<()> {
            let factory = agent_factory(|runtime, _| async move {
                anyhow::ensure!(runtime.agent().name.as_str() != "broken", "it cannot start");
                let answers = Script::Answers("ok".to_string());
                Ok(Box::new(ScriptedAgent::new(runtime, answers)) as Box<dyn Actor>)
            });
            library.register_agent_kind(
                PersonalityKind::Internal,
                &[],
                Default::default(),
                Threads::Several,
                factory,
            )
        }
    }

    /// Issue 593: a founder that cannot start after another was taken in and started has the
    /// opening taken back by its compensation - the other taken out of the channel and the session
    /// as if never taken in, no former participant, its join and leave in the history -, and the
    /// thread closed.
    #[tokio::test]
    async fn a_founder_that_cannot_start_takes_back_the_opening_and_whoever_was_founded() {
        let world = World::with(Vec::new(), vec![Arc::new(OneBroken)], |_| Ok(())).await;
        let personality = world.personality("helper", Some(world.alice), &[]).await;
        let helper = ActorId::Agent(world.agent("helper", world.alice, &personality).await);
        let broken = ActorId::Agent(world.agent("broken", world.alice, &personality).await);
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[], &[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);

        let refused = session
            .open_thread(
                &alice,
                main.id(),
                ThreadSpec {
                    circle: Circle::Closed,
                    founders: vec![helper, broken],
                    ..ThreadSpec::new(main.at_the_line(world.alice).await)
                },
            )
            .await
            .expect_err("the second cannot start");
        assert!(refused.to_string().contains("cannot start"), "{refused}");
        let listed = main.channel();
        assert!(!listed.lists(helper) && !listed.lists(broken), "out of the channel");
        assert!(listed.former.iter().all(|f| f.participant.actor_id() != helper), "never in");
        assert!(
            !session.session().takes_part(helper) && !session.session().takes_part(broken),
            "and out of the session"
        );
        let entries = main.history_entries().await;
        let joined = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ParticipantJoined { participant, .. } if *participant == helper
            )
        };
        let left = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::ParticipantLeft { participant, .. } if *participant == helper
            )
        };
        assert!(entries.iter().any(joined) && entries.iter().any(left), "{entries:#?}");
        let closed = |e: &Envelope| matches!(&e.event, ActorEvent::ThreadClosed { .. });
        assert!(entries.iter().any(closed), "the thread closed again");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
}
