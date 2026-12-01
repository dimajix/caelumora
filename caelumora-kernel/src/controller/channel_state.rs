//! `ChannelStateController`: the one writer of a channel's state - its history, its threads and
//! their delegations (issue 658).

use super::state::{LiveState, StateWriting};
use super::ChannelController;
use caelumora_domain::actor::{ActorId, EventContext};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{
    ChannelState, Delegated, Delegation, Opening, Said, ThreadId, ThreadState,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::history::{HistoryEntry, Recorded};
use caelumora_domain::store::StoreResult;
use caelumora_store::StateStore;
use std::sync::Arc;
use tracing::warn;

/// The one writer of a channel's state in this instance (issue 658): its history, its threads and
/// their delegations, held live per process (`ControllerManager::channel_state_controller`) and
/// reached by the controller of the channel's document. Every change is stored as it is made, under
/// the lock of its `LiveState`, and what the bus is told of it - a message said, a delegation let
/// go - is announced through the channel's document (`ChannelController`) once it is stored. What
/// runs in the channel follows what the controller answers: the running channel hands it what it
/// records, and has the delegates follow their delegations as they moved on.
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
        let (thread, sender) = (recorded.context.thread_id, recorded.sender);
        let in_line = recorded.thread().is_none_or(|of| of == ThreadId::line(self.channel.id()));
        let said = recorded
            .entry
            .published()
            .and_then(|entry| entry.said().cloned())
            .filter(|message| (in_line || message.addresses_a_user()) && message.is_heard())
            .map(|message| Said { message, thread });
        let entry = recorded.entry.clone();
        let mut state = self.state.write().await;
        if !state.history.enter(recorded) {
            return None;
        }
        let position = state.history.end().previous()?;
        let delegated = state.follow_given(&entry, position);
        let deferred = state.follow_deferred(&entry, thread);
        let read = state.follow_read(sender, &entry);
        let let_go = state.follow_giver(&entry, thread);
        let followed = delegated.into_iter().chain(deferred).chain(read);
        let moved = followed
            .chain(let_go.iter().copied())
            .filter_map(|thread| state.delegation(thread).map(|held| (thread, held.clone())))
            .collect();
        match Self::store(&mut state).await {
            Ok(()) => {
                if let Some(message) = said {
                    self.channel.announce_said(&message);
                }
                for thread in let_go {
                    self.channel.announce_delegation_let_go(thread);
                }
            }
            Err(e) => warn!("Cannot store the state of channel {}: {}", self.channel.id(), e),
        }
        Some((position, moved))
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

    /// Records the thread `thread` opened as `opening` says among the channel's threads (issue
    /// 557), and stores it.
    ///
    /// # Errors
    /// Whatever the store reports; the thread stays recorded, and is stored with the next change.
    pub(crate) async fn open(&self, thread: ThreadId, opening: Opening) -> StoreResult<()> {
        let mut state = self.state.write().await;
        let held = ThreadState { opening: Some(opening), closed: false, delegation: None };
        state.threads.insert(thread, held);
        Self::store(&mut state).await
    }

    /// Records `thread` closed (issue 557) - its delegation dropped with what was open of it -, and
    /// stores it; a thread the channel never had stays so.
    ///
    /// # Errors
    /// Whatever the store reports; the thread stays recorded closed, and is stored with the next
    /// change.
    pub(crate) async fn close(&self, thread: ThreadId) -> StoreResult<()> {
        let mut state = self.state.write().await;
        let Some(held) = state.threads.get_mut(&thread) else { return Ok(()) };
        held.closed = true;
        held.delegation = None;
        Self::store(&mut state).await
    }

    /// Records `delegation`'s briefs behind those of the delegation of `thread`, or as its
    /// delegation if it has none (`ThreadState::delegate`), and stores them - a store that fails is
    /// logged. The delegation as it now stands, and how the briefs were taken; `None` where they
    /// were not: a thread the channel does not have, delegated otherwise, or whose delegation was
    /// let go (issue 598).
    pub(crate) async fn delegate(
        &self,
        thread: ThreadId,
        delegation: Delegation,
    ) -> Option<(Delegation, Delegated)> {
        let mut state = self.state.write().await;
        let held = state.threads.get_mut(&thread)?;
        let delegated = held.delegate(delegation);
        if delegated == Delegated::Refused {
            return None;
        }
        let taken = held.delegation.clone()?;
        if let Err(e) = Self::store(&mut state).await {
            warn!("Cannot store the delegation into thread {}: {}", thread, e);
        }
        Some((taken, delegated))
    }

    /// Fits every message of the history into `classification` (`History::fit_into`, issue 133),
    /// as the channel was lowered to it, and stores it.
    ///
    /// # Errors
    /// Whatever the store reports; the history stays fitted, and is stored with the next change.
    pub(crate) async fn reclassify(&self, classification: &Classification) -> StoreResult<()> {
        let channel = Arc::clone(&self.channel.load());
        let own = EventContext::new(channel.session_id, channel.id, ActorId::None, String::new());
        let mut state = self.state.write().await;
        state.history.fit_into(&own, classification);
        Self::store(&mut state).await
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::test_kernel;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::{Circle, ThreadOrigin, Word};
    use caelumora_domain::message::MessageId;
    use caelumora_domain::session::SessionId;
    use caelumora_security::SecurityContext;
    use std::collections::VecDeque;

    /// Issue 658: the state of a channel has one writer in the instance - whoever asks for it while
    /// one lives is given that one -, and a thread opened or closed is stored as it is recorded,
    /// its delegation dropped with its closing. The channel's document is stored alone, without a
    /// session: the test is about what its state's controller holds and stores.
    #[tokio::test]
    async fn a_channels_state_has_one_writer_which_stores_a_thread_as_it_records_it() {
        let kernel = test_kernel();
        let mut channel = make_channel(SessionId::new(), "main");
        let system = SecurityContext::system();
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let id = channel.id;
        let controllers = kernel.controller_manager();
        let document = controllers.channel_controller(channel).await;
        let state = controllers.channel_state_controller(&document).await.unwrap();
        let again = controllers.channel_state_controller(&document).await.unwrap();
        assert!(Arc::ptr_eq(&state, &again), "one while it lives");
        let stored = || async {
            let states = kernel.state_store();
            states.get::<ChannelState>(id).await.unwrap().expect("stored as it was loaded")
        };

        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: ThreadId::line(id), message: MessageId::new() };
        let opening =
            Opening { origin, by: ActorId::System, circle: Circle::Closed, owned: Vec::new() };
        state.open(thread, opening).await.expect("opened");
        let opened = stored().await.threads.get(&thread).cloned().expect("stored at once");
        assert!(!opened.closed);
        let (giver, recipient) = (ActorId::System, ActorId::System);
        let briefs = VecDeque::new();
        let word = Word::NotDue;
        let delegation = Delegation { giver, recipient, initiator: giver, briefs, word };
        state.delegate(thread, delegation).await.expect("taken");
        state.close(thread).await.expect("closed");
        let closed = stored().await.threads.get(&thread).cloned().expect("still kept");
        assert!(closed.closed && closed.delegation.is_none(), "closed, its delegation dropped");
    }
}
