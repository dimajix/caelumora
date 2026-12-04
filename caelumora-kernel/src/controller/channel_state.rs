//! `ChannelStateController`: the one writer of a channel's state - its history, its threads and
//! their delegations (issue 658).

use super::state::{LiveState, StateWriting};
use super::ChannelController;
use crate::actor::ChannelAnswering;
use crate::channel::ChannelError;
use caelumora_api::actor::Answering;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, EventContext};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{
    ChannelState, Circle, Delegated, Delegation, Opening, Said, ThreadId, ThreadState,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::history::{Audience, HistoryEntry, Recorded};
use caelumora_domain::store::StoreResult;
use caelumora_security::SecurityContext;
use caelumora_store::StateStore;
use std::collections::BTreeSet;
use std::future::Future;
use std::iter;
use std::sync::Arc;
use tracing::{info, warn};

/// What a change of who takes part, or of the threads, recorded (`ChannelStateController::join`,
/// `leave`, `join_thread`, `leave_thread`, `open`, `close`), all of it stored in one.
#[derive(Debug)]
pub(crate) struct Announcements {
    /// Its announcements, each carrying its position, for a running channel to deliver.
    pub(crate) announced: Vec<Envelope>,
    /// The delegations they moved on, as they now stand, whose delegates are to follow them.
    pub(crate) moved: Vec<(ThreadId, Delegation)>,
    /// Whether they were stored: what was not stays recorded, and is stored with the next change -
    /// or goes, as the state of a channel that does not run is taken over anew (`take_stored`).
    pub(crate) stored: StoreResult<()>,
}

/// What entering one entry into the history did (`ChannelStateController::enter`): where it was
/// recorded, what others hear of it as news, and the delegations it let go and moved on, as they
/// now stand.
struct Entered {
    position: Position,
    said: Option<Said>,
    let_go: Vec<ThreadId>,
    moved: Vec<(ThreadId, Delegation)>,
}

/// The one writer of a channel's state in this instance (issue 658): its history, its threads and
/// their delegations, held live per process (`ControllerManager::channel_state_controller`) and
/// reached by the controller of the channel's document. Every change is stored as it is made, under
/// the lock of its `LiveState`, and what the event bus is told of it - a message said, a delegation
/// let go - is announced there through the channel's document (`ChannelController`) once it is
/// stored. What runs in the channel follows what the controller answers: the running channel hands
/// it what it records, and has the delegates follow their delegations as they moved on; of a thread
/// opened, closed or delegated into, and of who joins or leaves (issue 659), the controller makes
/// the channel's own word in the history itself, with the change (`enter_announcement`,
/// `enter_announcements`), and answers it, with its position, for the channel to deliver.
#[derive(Debug)]
pub(crate) struct ChannelStateController {
    state: LiveState<ChannelState>,
    /// The channel's document: what announces what is said in it, and what it is about.
    channel: Arc<ChannelController>,
}

impl ChannelStateController {
    /// The state of the channel whose document `channel` holds, as `store` keeps it - a new one,
    /// stored, if it keeps none. Made by the `ControllerManager`, which keeps one per channel.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(super) async fn load(
        store: Arc<dyn StateStore>,
        channel: Arc<ChannelController>,
    ) -> StoreResult<Self> {
        let id = channel.id();
        let state = match store.get::<ChannelState>(id).await? {
            Some(state) => state,
            None => {
                let mut state = ChannelState::new(id);
                store.put(id, &mut state).await?;
                state
            }
        };
        Ok(Self { state: LiveState::new(id, state, store), channel })
    }

    /// Takes the state over as the store keeps it now (`LiveState::take_stored`): as the channel
    /// starts, which another process may have run while this one held the controller - a frontend
    /// still holding the loop of an earlier run (issue 554).
    ///
    /// # Errors
    /// Whatever the store reports; the state is unchanged then.
    pub(crate) async fn take_stored(&self) -> StoreResult<()> {
        self.state.take_stored().await
    }

    /// Takes the state over as the store keeps it now (`take_stored`), and brings its history in
    /// line with the channel's document (reconciling, issues 590, 659): the leaves it missed
    /// (`ChannelState::missed_leaves`) - of one whose actor was removed and had not ended as its
    /// session stopped, or one let go while the history could not be stored - recorded at once, in
    /// the kernel's name (`in_systems_name`), each participant called as `named` names them, all
    /// until the end of the history now and in one write, in every thread of their memberships.
    /// Who let them go and when, the document keeps (`FormerParticipant::left`). What a channel is
    /// built from (`ChannelLoop::new`), and what a procedure reaching one that does not run finds
    /// it by (`ChannelAt::stopped`). Nothing is delivered: no actor runs yet.
    ///
    /// # Errors
    /// Whatever the store reports as the state is taken over; it is unchanged then. One that fails
    /// to store the leaves is logged: they stay recorded, and are stored with the next change - or
    /// go, as the state is taken over anew, which records them again (`Announcements::stored`).
    pub(crate) async fn reconcile_stored<F>(&self, named: impl Fn(ActorId) -> F) -> StoreResult<()>
    where
        F: Future<Output = String>,
    {
        self.take_stored().await?;
        let channel = self.channel.load();
        let missed = self.read(|state| state.missed_leaves(&channel)).await;
        if missed.is_empty() {
            return Ok(());
        }
        // Named before the state is held: naming asks the controllers.
        let mut named_missed = Vec::with_capacity(missed.len());
        for participant in missed {
            named_missed.push((participant, named(participant).await));
        }
        let system = self.in_systems_name();
        let mut state = self.state.write().await;
        let until = state.history().end();
        // Asked again of the document as it is now: one taken in again meanwhile left nothing.
        let still_missed = state.missed_leaves(&self.channel.load());
        let mut announcements = Vec::new();
        for (participant, name) in &named_missed {
            if still_missed.contains(participant) {
                info!(
                    "{} left channel {} while it did not run: recorded now",
                    participant, channel.id
                );
                let threads = taking_part_in(&state, *participant);
                announcements.extend(self.left(*participant, name, &threads, until, &system));
            }
        }
        let entered = self.enter_announcements(&mut state, announcements).await;
        if let Err(e) = entered.stored {
            warn!("Cannot store the leaves channel {} missed: {}", channel.id, e);
        }
        Ok(())
    }

    /// What `read` reads of the state as it stands, once a change under way is stored.
    pub(crate) async fn read<R>(&self, read: impl FnOnce(&ChannelState) -> R) -> R {
        self.state.read(read).await
    }

    /// Records `recorded` at the end of the history and stores it. What a delegate gave is
    /// followed in its delegation (`ChannelState::follow_given`), stored with it, and so is its
    /// recipient's turn ending with its answer deferred (issue 591), and what its giver did with
    /// what came back (issue 598): its reading, then its turn's end or its leave, which let the
    /// delegation go. Once stored, what others hear of a message in the line, or of one mentioning
    /// a user in another thread, as everybody may see it, is announced as news (issues 404, 557),
    /// and each delegation let go (`channel::DELEGATION_LET_GO`). A store that fails is logged: the
    /// entry stays recorded, and is stored with the next.
    ///
    /// Returns the position of its entry and the delegations it moved on, as they now stand -
    /// whose delegates are to follow them; `None` if nothing was recorded, a change of a message
    /// that changes nothing.
    pub(crate) async fn record(
        &self,
        recorded: Recorded,
    ) -> Option<(Position, Vec<(ThreadId, Delegation)>)> {
        let mut state = self.state.write().await;
        let entered = self.enter(&mut state, recorded)?;
        match Self::store(&mut state).await {
            Ok(()) => self.announce_entered(&entered),
            Err(e) => warn!("Cannot store the state of channel {}: {}", self.channel.id(), e),
        }
        Some((entered.position, entered.moved))
    }

    /// Enters `recorded` at the end of the history `state` holds and follows the delegations it
    /// moves on, as `record` says, storing nothing: what it did, `None` if nothing was entered.
    fn enter(
        &self,
        state: &mut StateWriting<'_, ChannelState>,
        recorded: Recorded,
    ) -> Option<Entered> {
        let (thread, sender) = (recorded.context.thread_id, recorded.sender);
        let in_line = recorded.thread().is_none_or(|of| of == ThreadId::line(self.channel.id()));
        let said = recorded
            .entry
            .published()
            .and_then(|entry| entry.said().cloned())
            .filter(|message| (in_line || message.addresses_a_user()) && message.is_heard())
            .map(|message| Said { message, thread });
        let entry = recorded.entry.clone();
        if !state.enter(recorded) {
            return None;
        }
        let position = state.history().end().previous()?;
        let delegated = state.follow_given(&entry, position);
        let deferred = state.follow_deferred(&entry, thread);
        let read = state.follow_read(sender, &entry);
        let let_go = state.follow_giver(&entry, thread);
        let followed = delegated.into_iter().chain(deferred).chain(read);
        let moved = followed
            .chain(let_go.iter().copied())
            .filter_map(|thread| state.delegation(thread).map(|held| (thread, held.clone())))
            .collect();
        Some(Entered { position, said, let_go, moved })
    }

    /// Announces on the event bus what `entered` said that others hear as news, and the
    /// delegations it let go - once it is stored.
    fn announce_entered(&self, entered: &Entered) {
        if let Some(message) = &entered.said {
            self.channel.announce_said(message);
        }
        for thread in &entered.let_go {
            self.channel.announce_delegation_let_go(*thread);
        }
    }

    /// Follows the channel refusing what `entry` records, if a delegate gave something with it
    /// (issue 557, `ChannelState::follow_refused`), and stores it - a store that fails is logged.
    /// The thread whose delegation it moved on, with the delegation as it now stands.
    pub(crate) async fn follow_refused(
        &self,
        entry: &HistoryEntry,
    ) -> Option<(ThreadId, Delegation)> {
        let mut state = self.state.write().await;
        let thread = state.follow_refused(entry)?;
        if let Err(e) = Self::store(&mut state).await {
            warn!("Cannot store the delegation into thread {}: {}", thread, e);
        }
        state.delegation(thread).map(|held| (thread, held.clone()))
    }

    /// Opens `thread` as `opening` says (issue 557): recorded among the channel's threads, and
    /// announced as `announcing` speaks - in its caller's name, in the thread it names, the line
    /// for the channel - at the end of the history (`ThreadOpened`), stored together
    /// (`enter_announcement`): the announcement, carrying its position, for the running channel to
    /// deliver, and whether it was stored.
    pub(crate) async fn open(
        &self,
        thread: ThreadId,
        opening: Opening,
        announcing: &Answering,
    ) -> Announcements {
        let origin = opening.origin;
        let mut state = self.state.write().await;
        let held = ThreadState { opening: Some(opening), closed: false, delegation: None };
        state.threads.insert(thread, held);
        let opened = announcing.envelope(ActorEvent::ThreadOpened { thread, origin });
        Self::enter_announcement(&mut state, opened).await
    }

    /// Closes `thread` (issue 557) - its delegation dropped with what was open of it -, announced
    /// as `announcing` speaks (`ThreadClosed`), stored together, as `open` opens one; `None` for a
    /// thread the channel does not have.
    pub(crate) async fn close(
        &self,
        thread: ThreadId,
        announcing: &Answering,
    ) -> Option<Announcements> {
        let mut state = self.state.write().await;
        let held = state.threads.get_mut(&thread)?;
        held.closed = true;
        held.delegation = None;
        let closed = announcing.envelope(ActorEvent::ThreadClosed { thread });
        Some(Self::enter_announcement(&mut state, closed).await)
    }

    /// Records `delegation`'s briefs behind those of the delegation of `thread`, or as its
    /// delegation if it has none (`ThreadState::delegate`); a delegation begun so is announced as
    /// `announcing` speaks - whom it is delegated to, `recipient_name` (`ThreadDelegated`, issue
    /// 621) -, stored together, as `open` opens a thread, and else the briefs are stored alone - a
    /// store that fails is logged. The delegation as it now stands, with its announcement if one
    /// was made; `None` where the briefs were not taken: a thread the channel does not have,
    /// delegated otherwise, or whose delegation was let go (issue 598).
    pub(crate) async fn delegate(
        &self,
        thread: ThreadId,
        delegation: Delegation,
        announcing: &Answering,
        recipient_name: String,
    ) -> Option<(Delegation, Option<Envelope>)> {
        let mut state = self.state.write().await;
        let held = state.threads.get_mut(&thread)?;
        let delegated = held.delegate(delegation);
        let taken = held.delegation.clone().filter(|_| delegated != Delegated::Refused)?;
        if delegated == Delegated::Begun {
            let recipient = taken.recipient;
            let event = ActorEvent::ThreadDelegated { thread, recipient, recipient_name };
            let begun = Self::enter_announcement(&mut state, announcing.envelope(event)).await;
            if let Err(e) = begun.stored {
                warn!("Cannot store the delegation into thread {}: {}", thread, e);
            }
            return Some((taken, begun.announced.into_iter().next()));
        }
        if let Err(e) = Self::store(&mut state).await {
            warn!("Cannot store the delegation into thread {}: {}", thread, e);
        }
        Some((taken, None))
    }

    /// Records `participant`, called `name`, joining the channel in `threads` - first, in the
    /// thread it counts as joined in (`ThreadId::joined_in`), what it was given of the history from
    /// `from` on, if anything before the end, to it alone and in the system's name, naming whom
    /// `announcing` speaks for (`HistoryShared`, issue 417) -, its join announced in each as
    /// `announcing` speaks (`ParticipantJoined`, issues 408, 602), that thread's first
    /// (`enter_announcements`). One whose membership is still open somewhere - let go while its
    /// leave was not recorded - has that leave recorded first, in the kernel's name, so that a join
    /// begins a membership (issue 659). The announcements, each carrying its position, and the
    /// delegations they moved on.
    pub(crate) async fn join(
        &self,
        participant: ActorId,
        name: String,
        threads: &BTreeSet<ThreadId>,
        from: Option<Position>,
        announcing: &Answering,
    ) -> Announcements {
        let mut state = self.state.write().await;
        let end = state.history().end();
        let open = taking_part_in(&state, participant);
        let mut announcements = self.left(participant, &name, &open, end, &self.in_systems_name());
        let joined_in = ThreadId::joined_in(self.channel.id(), threads);
        if let Some(from) = from.filter(|from| *from < end) {
            let shared = ActorEvent::HistoryShared {
                participant,
                from,
                by: announcing.event_context.sender_id,
                by_name: announcing.event_context.sender_name.clone(),
            };
            announcements.push(self.in_systems_name().in_thread(joined_in).envelope(shared));
        }
        let others = threads.iter().copied().filter(|thread| *thread != joined_in);
        for thread in iter::once(joined_in).chain(others) {
            let into_channel = thread == joined_in;
            let joined =
                ActorEvent::ParticipantJoined { participant, name: name.clone(), into_channel };
            announcements.push(announcing.clone().in_thread(thread).envelope(joined));
        }
        self.enter_announcements(&mut state, announcements).await
    }

    /// Records `participant`, called `name`, leaving the channel from every thread it has a
    /// membership in, as the attendance holds them - nothing delivered to it from `until` on -, its
    /// leave announced in each as `announcing` speaks (`ParticipantLeft`, issues 408, 602), that of
    /// the thread it counts as joined in as its leave of the channel (`enter_announcements`);
    /// nothing for one without a membership. The announcements, each carrying its position, and
    /// the delegations they moved on - a giver's leave lets a delegation go.
    pub(crate) async fn leave(
        &self,
        participant: ActorId,
        name: String,
        until: Position,
        announcing: &Answering,
    ) -> Announcements {
        let mut state = self.state.write().await;
        let threads = taking_part_in(&state, participant);
        let announcements = self.left(participant, &name, &threads, until, announcing);
        self.enter_announcements(&mut state, announcements).await
    }

    /// Records `participant`, called `name`, joining `thread` alone as `announcing` speaks
    /// (issue 602), as `join` records it in a further thread, as its memberships allow it
    /// (`require_entering`); answered as `join` answers.
    ///
    /// # Errors
    /// As `require_entering`.
    pub(crate) async fn join_thread(
        &self,
        participant: ActorId,
        name: String,
        thread: ThreadId,
        several: bool,
        announcing: &Answering,
    ) -> Result<Announcements, ChannelError> {
        let mut state = self.state.write().await;
        self.entering(&state, participant, thread, several)?;
        let joined = ActorEvent::ParticipantJoined { participant, name, into_channel: false };
        let announcements = vec![announcing.clone().in_thread(thread).envelope(joined)];
        Ok(self.enter_announcements(&mut state, announcements).await)
    }

    /// Records `participant`, called `name`, leaving `thread` alone as `announcing` speaks
    /// (issue 602), nothing delivered to it there from the end of the history on, as its
    /// memberships allow it (`require_leaving`); answered as `leave` answers.
    ///
    /// # Errors
    /// As `require_leaving`.
    pub(crate) async fn leave_thread(
        &self,
        participant: ActorId,
        name: String,
        thread: ThreadId,
        announcing: &Answering,
    ) -> Result<Announcements, ChannelError> {
        let mut state = self.state.write().await;
        self.leaving(&state, participant, thread)?;
        let until = state.history().end();
        let left = ActorEvent::ParticipantLeft { participant, name, until, out_of_channel: false };
        let announcements = vec![announcing.clone().in_thread(thread).envelope(left)];
        Ok(self.enter_announcements(&mut state, announcements).await)
    }

    /// Nothing if `participant` may come into `thread` as well, as `join_thread` asks it of its
    /// memberships (issue 602): it has one, the thread is open and its circle not closed, it takes
    /// part there not yet, and it takes part in several threads (`several`,
    /// `ResolvedParticipant::takes_part_in_several_threads`) - for whoever asks ahead, before the
    /// change is handed on (`ChannelLoop::take_into_thread`).
    ///
    /// # Errors
    /// `ChannelError::NotAParticipant` for one without a membership, `ThreadNotOpen`,
    /// `ClosedCircle`, `AlreadyInThread`, `InOneThreadAlone`.
    pub(crate) async fn require_entering(
        &self,
        participant: ActorId,
        thread: ThreadId,
        several: bool,
    ) -> Result<(), ChannelError> {
        self.state.read(|state| self.entering(state, participant, thread, several)).await
    }

    /// Nothing if `participant` may leave `thread` alone, as `leave_thread` asks it of its
    /// memberships (issue 602): it takes part there, and in another - the last thread it leaves by
    /// leaving the channel -, for whoever asks ahead.
    ///
    /// # Errors
    /// `ChannelError::NotInThread`, `LastThread`.
    pub(crate) async fn require_leaving(
        &self,
        participant: ActorId,
        thread: ThreadId,
    ) -> Result<(), ChannelError> {
        self.state.read(|state| self.leaving(state, participant, thread)).await
    }

    /// Whether `thread` draws `participant` in (issue 602): as it may come into it
    /// (`require_entering`), and it takes part in a thread whose circle is open - who takes part in
    /// closed circles alone, a sub-agent, stays in them. Whether the channel runs or not.
    pub(crate) async fn draws_in(
        &self,
        participant: ActorId,
        thread: ThreadId,
        several: bool,
    ) -> bool {
        let draws = |state: &ChannelState| {
            let open = |there: &ThreadId| state.circle(*there) == Some(Circle::Open);
            self.entering(state, participant, thread, several).is_ok()
                && taking_part_in(state, participant).iter().any(open)
        };
        self.state.read(draws).await
    }

    /// `require_entering` of `state`.
    fn entering(
        &self,
        state: &ChannelState,
        participant: ActorId,
        thread: ThreadId,
        several: bool,
    ) -> Result<(), ChannelError> {
        let channel = self.channel.id();
        let threads = taking_part_in(state, participant);
        if threads.is_empty() {
            return Err(ChannelError::NotAParticipant { participant, channel });
        }
        match state.circle(thread) {
            None => return Err(ChannelError::ThreadNotOpen { thread, channel }),
            Some(Circle::Closed) => return Err(ChannelError::ClosedCircle { thread, channel }),
            Some(Circle::Open) => {}
        }
        if threads.contains(&thread) {
            return Err(ChannelError::AlreadyInThread { participant, thread, channel });
        }
        if !several {
            return Err(ChannelError::InOneThreadAlone { participant, channel });
        }
        Ok(())
    }

    /// `require_leaving` of `state`.
    fn leaving(
        &self,
        state: &ChannelState,
        participant: ActorId,
        thread: ThreadId,
    ) -> Result<(), ChannelError> {
        let channel = self.channel.id();
        let threads = taking_part_in(state, participant);
        if !threads.contains(&thread) {
            return Err(ChannelError::NotInThread { participant, thread, channel });
        }
        if threads.len() == 1 {
            return Err(ChannelError::LastThread { participant, thread, channel });
        }
        Ok(())
    }

    /// The leave of `participant`, called `name`, from `threads` - nothing delivered to it from
    /// `until` on -, announced in each as `announcing` speaks, that of the thread it counts as
    /// joined in as its leave of the channel: what `leave` records, and `join` of one whose
    /// membership is still open.
    fn left(
        &self,
        participant: ActorId,
        name: &str,
        threads: &BTreeSet<ThreadId>,
        until: Position,
        announcing: &Answering,
    ) -> Vec<Envelope> {
        let left_in = ThreadId::joined_in(self.channel.id(), threads);
        let left = threads.iter().map(|thread| {
            let out_of_channel = *thread == left_in;
            let name = name.to_string();
            let left = ActorEvent::ParticipantLeft { participant, name, until, out_of_channel };
            announcing.clone().in_thread(*thread).envelope(left)
        });
        left.collect()
    }

    /// Records each of `announcements` - the channel's own word of a change of who takes part,
    /// which goes to whom its recipients name (`Audience::Everybody`) - as `record` records an
    /// entry, in order, and stores them in one, under the lock `state` holds; one in a thread the
    /// channel does not hold open is dropped, unrecorded, as it cannot be delivered there. What was
    /// let go is announced once stored.
    async fn enter_announcements(
        &self,
        state: &mut StateWriting<'_, ChannelState>,
        announcements: Vec<Envelope>,
    ) -> Announcements {
        let mut announced = Vec::with_capacity(announcements.len());
        let mut moved = Vec::new();
        let mut entered_all = Vec::new();
        for mut announcement in announcements {
            let thread = announcement.context.thread_id;
            if !state.is_open(thread) {
                warn!("Dropped {}: the channel has no thread {}", announcement.describe(), thread);
                continue;
            }
            let sender = announcement.context.sender_id;
            let recorded = Recorded::of(&announcement, sender, Audience::Everybody);
            let entered = recorded.and_then(|recorded| self.enter(state, recorded));
            announcement.context.position = entered.as_ref().map(|entered| entered.position);
            if let Some(entered) = entered {
                moved.extend(entered.moved.iter().cloned());
                entered_all.push(entered);
            }
            announced.push(announcement);
        }
        // Nothing to store where nothing was entered, as a change that changed nothing.
        let stored = match entered_all.is_empty() {
            true => Ok(()),
            false => Self::store(state).await,
        };
        if stored.is_ok() {
            entered_all.iter().for_each(|entered| self.announce_entered(entered));
        }
        Announcements { announced, moved, stored }
    }

    /// How the channel speaks in the kernel's name, in its line: what it records itself in it - a
    /// leave its history missed (`join`, `reconcile_stored`) -, and what a procedure records in it
    /// as it takes a change back.
    pub(crate) fn in_systems_name(&self) -> Answering {
        let channel = self.channel.load();
        let name = ActorId::System.fixed_name().unwrap_or_default();
        let system = SecurityContext::system();
        Answering::in_channel(channel.session_id, channel.id, name, &system)
    }

    /// Fits every message of the history into `classification` (`History::fit_into`, issue 133),
    /// as the channel was lowered to it, and stores it.
    ///
    /// # Errors
    /// Whatever the store reports; the history stays fitted, and is stored with the next change.
    pub(crate) async fn reclassify(&self, classification: &Classification) -> StoreResult<()> {
        let channel = self.channel.load();
        let own = EventContext::new(channel.session_id, channel.id, ActorId::None, String::new());
        let mut state = self.state.write().await;
        state.fit_into(&own, classification);
        Self::store(&mut state).await
    }

    /// Enters `announcement` - the channel's own word of a change of a thread, which goes to whom
    /// its recipients name (`Audience::Everybody`) - at the end of the history `state` holds, and
    /// stores the state with the change made before it: the announcement, carrying its position,
    /// if the history took it, and whether it was stored - what was not stays, and is stored with
    /// the next. Such an entry follows no delegation and says nothing (`record`).
    async fn enter_announcement(
        state: &mut StateWriting<'_, ChannelState>,
        mut announcement: Envelope,
    ) -> Announcements {
        let sender = announcement.context.sender_id;
        let recorded = Recorded::of(&announcement, sender, Audience::Everybody);
        let entered = recorded.is_some_and(|recorded| state.enter(recorded));
        announcement.context.position = state.history().end().previous().filter(|_| entered);
        let stored = Self::store(state).await;
        let announced = entered.then_some(announcement).into_iter().collect();
        Announcements { announced, moved: Vec::new(), stored }
    }

    /// Stores `state`, the channel's, and then lets go of what its history holds before its window
    /// (`ChannelState::keep_window`, issue 379): the store has it.
    ///
    /// # Errors
    /// Whatever the store reports; nothing is let go then.
    async fn store(state: &mut StateWriting<'_, ChannelState>) -> StoreResult<()> {
        state.store().await?;
        state.keep_window();
        Ok(())
    }
}

/// What the tests do with a channel's state past what it records: keep a thread as the channel
/// builds it as it starts, opened by nobody and announced nowhere (`ChannelLoop::forge_delegate`).
#[cfg(any(test, feature = "test-support"))]
impl ChannelStateController {
    /// Keeps `held` as the thread `thread`, stored, nothing recorded of it.
    ///
    /// # Panics
    /// If it cannot be stored.
    #[expect(clippy::expect_used, reason = "test code: a thread a test keeps is stored")]
    pub(crate) async fn keep_thread(&self, thread: ThreadId, held: ThreadState) {
        let mut state = self.state.write().await;
        state.threads.insert(thread, held);
        Self::store(&mut state).await.expect("the thread is stored");
    }
}

/// The threads `participant` has a membership in, as `state`'s attendance holds them.
fn taking_part_in(state: &ChannelState, participant: ActorId) -> BTreeSet<ThreadId> {
    state.attendance().memberships(participant).into_keys().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::test_kernel;
    use async_trait::async_trait;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::channel::{Circle, ThreadOrigin, Word};
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::digest::Digest;
    use caelumora_domain::history::Attended;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::query::{FieldPath, Filter};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::state::{ChainReader, Fold, PartKey, StateKey, StateKind};
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_store::history::{Histories, HistoryStore};
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::{FoldedDocument, StateWrite, StoredDocument};
    use serde_json::Value;
    use std::collections::BTreeMap;
    use std::collections::VecDeque;
    use std::ops::Range;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Issue 658: the state of a channel has one writer in the instance - whoever asks for it while
    /// one lives is given that one -, and a thread opened, delegated into or closed is stored with
    /// its announcement, which carries where it was recorded; its delegation is dropped with its
    /// closing. The channel's document is stored alone, without a session: the test is about what
    /// its state's controller holds and stores.
    #[tokio::test]
    async fn a_channels_state_has_one_writer_which_stores_a_thread_with_its_announcement() {
        let kernel = test_kernel();
        let mut channel = make_channel(SessionId::new(), "main");
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let controllers = kernel.controller_manager();
        let document = controllers.channel_controller(channel).await;
        let state = controllers.channel_state_controller(&document).await.unwrap();
        let again = controllers.channel_state_controller(&document).await.unwrap();
        assert!(Arc::ptr_eq(&state, &again), "one while it lives");
        let stored = || async {
            let states = kernel.state_store();
            states.get::<ChannelState>(id).await.unwrap().expect("stored as it was loaded")
        };
        let announcing =
            Answering::in_channel(session, id, "system", &system).in_thread(ThreadId::line(id));
        let recorded_last = |announced: Option<Envelope>| async {
            let at = announced.and_then(|announced| announced.context.position).expect("recorded");
            assert_eq!(stored().await.history().end(), at.next(), "stored with it");
        };

        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: ThreadId::line(id), message: MessageId::new() };
        let opening =
            Opening { origin, by: ActorId::System, circle: Circle::Closed, owned: Vec::new() };
        recorded_last(state.open(thread, opening, &announcing).await.announced.pop()).await;
        let opened = stored().await.threads.get(&thread).cloned().expect("stored at once");
        assert!(!opened.closed);
        let (giver, recipient) = (ActorId::System, ActorId::System);
        let briefs = VecDeque::new();
        let word = Word::NotDue;
        let delegation = Delegation { giver, recipient, initiator: giver, briefs, word };
        let name = "system".to_string();
        let taken = state.delegate(thread, delegation, &announcing, name).await;
        let (_, begun) = taken.expect("taken");
        recorded_last(begun).await;
        let closed = state.close(thread, &announcing).await.expect("held");
        recorded_last(closed.announced.into_iter().next()).await;
        let closed = stored().await.threads.get(&thread).cloned().expect("still kept");
        assert!(closed.closed && closed.delegation.is_none(), "closed, its delegation dropped");
    }

    /// A state store over `store` whose writes fail while `failing` is set.
    #[derive(Debug)]
    struct FailingWrites {
        store: Arc<MemoryStore>,
        failing: AtomicBool,
    }

    #[async_trait]
    impl StateStore for FailingWrites {
        async fn document(
            &self,
            kind: StateKind,
            key: StateKey,
        ) -> StoreResult<Option<StoredDocument>> {
            self.store.document(kind, key).await
        }

        async fn write(
            &self,
            kind: StateKind,
            key: StateKey,
            write: StateWrite,
        ) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("the store fails".to_string()));
            }
            self.store.write(kind, key, write).await
        }

        fn chain(&self, chain: PartKey) -> Box<dyn ChainReader + '_> {
            self.store.chain(chain)
        }

        async fn kept(
            &self,
            part: PartKey,
            digests: &[Digest],
        ) -> StoreResult<BTreeMap<Digest, Value>> {
            self.store.kept(part, digests).await
        }

        async fn items(
            &self,
            chain: PartKey,
            about: Option<&[MessageId]>,
        ) -> StoreResult<Vec<(Position, Value)>> {
            self.store.items(chain, about).await
        }

        async fn items_before(
            &self,
            chain: PartKey,
            range: Range<Position>,
            filter: Option<&Filter<FieldPath>>,
            limit: usize,
        ) -> StoreResult<Vec<(Position, Value)>> {
            self.store.items_before(chain, range, filter, limit).await
        }

        async fn folded(&self, chain: PartKey) -> StoreResult<Option<FoldedDocument>> {
            self.store.folded(chain).await
        }

        async fn refold(&self, chain: PartKey, fold: &dyn Fold) -> StoreResult<()> {
            self.store.refold(chain, fold).await
        }

        async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>> {
            self.store.under_way(kind).await
        }

        async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()> {
            self.store.delete_channel(channel).await
        }

        async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()> {
            self.store.delete_held_by(holder).await
        }
    }

    /// Issue 659: the attendance a channel's state holds is the one its history's fold keeps once
    /// stored - also after a fitting, a node the attendance takes in without a change, and after a
    /// put that failed and the next that did not -, and it comes with the state as it is loaded.
    #[tokio::test]
    async fn the_attendance_a_channels_state_holds_is_the_one_its_store_folds() {
        let kernel = test_kernel();
        let mut channel = make_channel(SessionId::new(), "main");
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let document = kernel.controller_manager().channel_controller(channel).await;
        let memory = Arc::new(MemoryStore::new());
        let failing = AtomicBool::new(false);
        let store = Arc::new(FailingWrites { store: Arc::clone(&memory), failing });
        let states: Arc<dyn StateStore> = Arc::<FailingWrites>::clone(&store);
        let state = ChannelStateController::load(states, Arc::clone(&document)).await.unwrap();
        let histories = Histories::over(Arc::<MemoryStore>::clone(&memory));
        let line = ThreadId::line(id);
        let announcing = Answering::in_channel(session, id, "system", &system).in_thread(line);
        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let opening =
            Opening { origin, by: ActorId::System, circle: Circle::Open, owned: Vec::new() };
        assert!(state.open(thread, opening, &announcing).await.stored.is_ok(), "opened");
        let everyone = [(); 3].map(|()| ActorId::User(UserId::new()));
        let [alice, bob, carol] = everyone;
        let held = async |state: &ChannelStateController| {
            let attendance = |state: &ChannelState| {
                let of = everyone.map(|actor| state.attendance().of_participant(actor));
                (state.attendance().attending(), of)
            };
            state.read(attendance).await
        };
        let stored = async || {
            let mut of = Vec::new();
            for actor in everyone {
                of.push(histories.attendance(id, actor).await.unwrap());
            }
            let of: [Vec<Attended>; 3] = of.try_into().unwrap();
            (histories.attending(id).await.unwrap(), of)
        };
        let (both, in_line) = (BTreeSet::from([line, thread]), BTreeSet::from([line]));
        let joined = state.join(alice, "alice".into(), &both, None, &announcing).await;
        assert!(joined.stored.is_ok());
        let joined = state.join(bob, "bob".into(), &in_line, None, &announcing);
        assert!(joined.await.stored.is_ok());
        assert_eq!(held(&state).await, stored().await, "as joined");
        assert!(held(&state).await.0.contains_key(&bob), "who joined attends");

        let lowered = Classification::general(Confidentiality::Public);
        state.reclassify(&lowered).await.unwrap();
        assert_eq!(held(&state).await, stored().await, "after a fitting, folded anew whole");

        store.failing.store(true, Ordering::SeqCst);
        let end = state.read(|state| state.history().end()).await;
        let left = state.leave(bob, "bob".into(), end, &announcing);
        assert!(left.await.stored.is_err(), "the put fails");
        assert!(!held(&state).await.0.contains_key(&bob), "left as the state holds it");
        store.failing.store(false, Ordering::SeqCst);
        let joined = state.join(carol, "carol".into(), &in_line, None, &announcing);
        assert!(joined.await.stored.is_ok(), "stored with what failed before");
        assert_eq!(held(&state).await, stored().await, "after a put that failed and the next");

        let states: Arc<dyn StateStore> = memory;
        let loaded = ChannelStateController::load(states, document).await.unwrap();
        assert_eq!(held(&loaded).await, held(&state).await, "loaded with the state");
    }

    /// Issue 659: who joins or leaves is recorded by the channel's state, in each thread it takes
    /// part in - its join of the channel, and its leave, in the thread it counts as joined in -,
    /// each announcement carrying where it was recorded, and its attendance follows.
    #[tokio::test]
    async fn who_joins_or_leaves_is_recorded_by_the_channels_state() {
        let kernel = test_kernel();
        let mut channel = make_channel(SessionId::new(), "main");
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let controllers = kernel.controller_manager();
        let document = controllers.channel_controller(channel).await;
        let state = controllers.channel_state_controller(&document).await.unwrap();
        let line = ThreadId::line(id);
        let announcing = Answering::in_channel(session, id, "system", &system).in_thread(line);
        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let opening =
            Opening { origin, by: ActorId::System, circle: Circle::Closed, owned: Vec::new() };
        assert!(state.open(thread, opening, &announcing).await.stored.is_ok(), "opened");
        let participant = ActorId::User(UserId::new());
        let threads = BTreeSet::from([line, thread]);
        let attending = async || kernel.history_store().attending(id).await.unwrap();

        let from = Some(Position::START);
        let Announcements { announced: joined, stored, .. } =
            state.join(participant, "alice".into(), &threads, from, &announcing).await;
        let what: Vec<_> = joined
            .iter()
            .map(|announced| {
                assert!(announced.context.position.is_some(), "recorded");
                let thread = announced.context.thread_id;
                match &announced.event {
                    ActorEvent::HistoryShared { .. } => (thread, "given"),
                    ActorEvent::ParticipantJoined { into_channel: true, .. } => (thread, "channel"),
                    ActorEvent::ParticipantJoined { .. } => (thread, "thread"),
                    other => panic!("a join, not {other:?}"),
                }
            })
            .collect();
        assert!(stored.is_ok(), "stored");
        let expected = [(line, "given"), (line, "channel"), (thread, "thread")];
        assert_eq!(what, expected, "what it was given first, then the channel's join in its line");
        assert_eq!(joined[0].context.sender_id, ActorId::System, "given in the system's name");
        assert_eq!(attending().await.get(&participant), Some(&threads), "attending both");

        let end = state.read(|state| state.history().end()).await;
        let Announcements { announced: left, .. } =
            state.leave(participant, "alice".into(), end, &announcing).await;
        let of_channel: Vec<_> = left
            .iter()
            .filter(|announced| announced.context.position.is_some())
            .filter(|announced| {
                matches!(announced.event, ActorEvent::ParticipantLeft { out_of_channel: true, .. })
            })
            .map(|announced| announced.context.thread_id)
            .collect();
        assert_eq!((left.len(), of_channel), (2, vec![line]), "left both, the channel in its line");
        assert!(!attending().await.contains_key(&participant), "attending no longer");

        assert!(state.close(thread, &announcing).await.expect("closed").stored.is_ok());
        let refused = state.leave_thread(participant, "alice".into(), thread, &announcing).await;
        assert!(
            matches!(refused, Err(ChannelError::NotInThread { .. })),
            "nobody takes part there"
        );
    }

    /// Issue 659: who comes into a thread and who leaves one is refused by the channel's state as
    /// their memberships say (`require_entering`, `require_leaving`); a join of one whose
    /// membership is still open records that leave first, in the kernel's name, so that the join
    /// begins a membership.
    #[tokio::test]
    async fn who_takes_part_where_is_asked_of_the_channels_state() {
        let kernel = test_kernel();
        let mut channel = make_channel(SessionId::new(), "main");
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let controllers = kernel.controller_manager();
        let document = controllers.channel_controller(channel).await;
        let state = controllers.channel_state_controller(&document).await.unwrap();
        let line = ThreadId::line(id);
        let hers = SecurityContext::new(ActorId::User(UserId::new()), session, id);
        let announcing = Answering::in_channel(session, id, "alice", &hers).in_thread(line);
        let open_with = async |circle| {
            let thread = ThreadId::new();
            let origin = ThreadOrigin { thread: line, message: MessageId::new() };
            let opening = Opening { origin, by: ActorId::System, circle, owned: Vec::new() };
            assert!(state.open(thread, opening, &announcing).await.stored.is_ok());
            thread
        };
        let (open, closed) = (open_with(Circle::Open).await, open_with(Circle::Closed).await);
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let in_line = BTreeSet::from([line]);
        assert!(state
            .join(alice, "alice".into(), &in_line, None, &announcing)
            .await
            .stored
            .is_ok());

        let joining = async |who, thread, several| {
            state.join_thread(who, "who".into(), thread, several, &announcing).await.err()
        };
        let refused = joining(bob, open, true).await;
        assert!(matches!(refused, Some(ChannelError::NotAParticipant { .. })), "{refused:?}");
        let refused = joining(alice, closed, true).await;
        assert!(matches!(refused, Some(ChannelError::ClosedCircle { .. })), "{refused:?}");
        let refused = joining(alice, open, false).await;
        assert!(matches!(refused, Some(ChannelError::InOneThreadAlone { .. })), "{refused:?}");
        assert!(joining(alice, open, true).await.is_none(), "into the open thread as well");
        let refused = joining(alice, open, true).await;
        assert!(matches!(refused, Some(ChannelError::AlreadyInThread { .. })), "{refused:?}");

        let leaving = async |thread| {
            state.leave_thread(alice, "alice".into(), thread, &announcing).await.err()
        };
        assert!(leaving(line).await.is_none(), "out of the line, in the thread still");
        let refused = leaving(line).await;
        assert!(matches!(refused, Some(ChannelError::NotInThread { .. })), "{refused:?}");
        let refused = leaving(open).await;
        assert!(matches!(refused, Some(ChannelError::LastThread { .. })), "{refused:?}");

        let joined = state.join(alice, "alice".into(), &in_line, None, &announcing).await;
        let what: Vec<_> = joined
            .announced
            .iter()
            .map(|announced| match &announced.event {
                ActorEvent::ParticipantLeft { .. } => (announced.context.sender_id, "left"),
                ActorEvent::ParticipantJoined { .. } => (announced.context.sender_id, "joined"),
                other => panic!("a leave or a join, not {other:?}"),
            })
            .collect();
        assert_eq!(
            what,
            [(ActorId::System, "left"), (hers.caller_id, "joined")],
            "who joins again"
        );
        let memberships = state.read(|state| state.attendance().memberships(alice)).await;
        assert_eq!(memberships.into_keys().collect::<Vec<_>>(), [line], "a membership begun anew");
    }

    /// Issue 659: taking a state over records the leaves its history missed of those the channel's
    /// document keeps as former participants, in the kernel's name, named as asked, until the end
    /// of the history as it was taken over - once: taken over again, nothing more is recorded.
    #[tokio::test]
    async fn taking_a_state_over_records_the_leaves_its_history_missed_once() {
        use caelumora_domain::channel::{FormerParticipant, Participant};
        use caelumora_domain::history::Reader;
        use caelumora_domain::removal::Removal;

        let kernel = test_kernel();
        let alice = UserId::new();
        let bob = UserId::new();
        let mut channel = make_channel(SessionId::new(), "main");
        let former = |user| FormerParticipant {
            participant: Participant::User(user),
            left: Removal::now(ActorId::System),
        };
        channel.former = vec![former(alice), former(bob)];
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let controllers = kernel.controller_manager();
        let document = controllers.channel_controller(channel).await;
        let state = controllers.channel_state_controller(&document).await.unwrap();
        let line = ThreadId::line(id);
        let announcing = Answering::in_channel(session, id, "system", &system).in_thread(line);
        let (alice, bob) = (ActorId::User(alice), ActorId::User(bob));
        let in_line = BTreeSet::from([line]);
        for user in [alice, bob] {
            let joined = state.join(user, user.to_string(), &in_line, None, &announcing).await;
            assert!(joined.stored.is_ok(), "a membership open, as the leave was missed");
        }
        let channel = document.load();
        let missed = async || state.read(|state| state.missed_leaves(&channel)).await;
        assert_eq!(missed().await, [alice, bob]);
        let end = state.read(|state| state.history().end()).await;

        let named = |participant| async move { format!("named {participant}") };
        state.reconcile_stored(named).await.expect("taken over");
        assert!(missed().await.is_empty(), "both leaves recorded");
        let history = kernel.history_store();
        let page = history.page(id, &Reader::Channel, Position::START, None, 1000, None);
        let left: Vec<_> = page
            .await
            .unwrap()
            .entries()
            .filter_map(|entry| match entry {
                HistoryEntry::ParticipantLeft { participant, name, by, until, .. } => {
                    Some((*participant, name.clone(), *by, *until))
                }
                _ => None,
            })
            .collect();
        let recorded = |user: ActorId| (user, format!("named {user}"), ActorId::System, end);
        assert_eq!(
            left,
            [recorded(alice), recorded(bob)],
            "named, in the kernel's name, until the end as taken over, stored"
        );

        let end = state.read(|state| state.history().end()).await;
        state.reconcile_stored(named).await.expect("taken over again");
        assert_eq!(state.read(|state| state.history().end()).await, end, "nothing more recorded");
    }

    /// Issue 659: a leave taken over while the store fails to write is answered as taken over and
    /// kept recorded - nothing missed any more -, and stored with the next change.
    #[tokio::test]
    async fn a_leave_reconciled_while_the_store_fails_is_stored_with_the_next_change() {
        use caelumora_domain::channel::{FormerParticipant, Participant};
        use caelumora_domain::removal::Removal;

        let kernel = test_kernel();
        let alice = UserId::new();
        let mut channel = make_channel(SessionId::new(), "main");
        let left = Removal::now(ActorId::System);
        channel.former = vec![FormerParticipant { participant: Participant::User(alice), left }];
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let (session, id) = (channel.session_id, channel.id);
        let document = kernel.controller_manager().channel_controller(channel).await;
        let memory = Arc::new(MemoryStore::new());
        let failing = AtomicBool::new(false);
        let store = Arc::new(FailingWrites { store: Arc::clone(&memory), failing });
        let states: Arc<dyn StateStore> = Arc::<FailingWrites>::clone(&store);
        let state = ChannelStateController::load(states, Arc::clone(&document)).await.unwrap();
        let histories = Histories::over(Arc::<MemoryStore>::clone(&memory));
        let line = ThreadId::line(id);
        let announcing = Answering::in_channel(session, id, "system", &system).in_thread(line);
        let in_line = BTreeSet::from([line]);
        let alice = ActorId::User(alice);
        let joined = state.join(alice, "alice".into(), &in_line, None, &announcing).await;
        assert!(joined.stored.is_ok(), "her membership open, as her leave was missed");

        store.failing.store(true, Ordering::SeqCst);
        let named = |participant| async move { format!("named {participant}") };
        state.reconcile_stored(named).await.expect("taken over, though the leave is not stored");
        let channel = document.load();
        let missed = state.read(|state| state.missed_leaves(&channel)).await;
        assert!(missed.is_empty(), "her leave recorded");
        let attending = async || histories.attending(id).await.unwrap();
        assert!(attending().await.contains_key(&alice), "not stored yet");

        store.failing.store(false, Ordering::SeqCst);
        let bob = ActorId::User(UserId::new());
        let joined = state.join(bob, "bob".into(), &in_line, None, &announcing).await;
        assert!(joined.stored.is_ok(), "the next change stored");
        assert!(!attending().await.contains_key(&alice), "her leave stored with it");
    }
}
