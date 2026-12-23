//! The states of the users in channels, each reached by that user alone (`UserChannelStates`), and
//! written by one controller (`UserChannelStateController`), which is had from there alone.

use super::live_state::LiveState;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ChannelId, ThreadId};
use caelumora_domain::history::{Reader, Takes};
use caelumora_domain::message::MessageId;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::state::State;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::user::{ReadMark, UserChannelState, UserId};
use caelumora_entity::registry::LiveRegistry;
use caelumora_security::SecurityContext;
use caelumora_store::history::HistoryStore;
use caelumora_store::{EntityStore, StateStore};
use std::fmt;
use std::sync::Arc;
use tracing::debug;

/// The states of the users in channels, each reached by that user alone.
///
/// One controller writes a user's state in a channel. It is held by whoever writes the state, and
/// loaded anew once nobody does.
pub struct UserChannelStates {
    states: Arc<dyn StateStore>,
    /// Where a channel is reached, as the user reads it.
    channels: Arc<dyn EntityStore<Channel>>,
    /// Where a message a user marks read is found, as they see it.
    histories: Arc<dyn HistoryStore>,
    controllers: LiveRegistry<(UserId, ChannelId), UserChannelStateController>,
}

impl fmt::Debug for UserChannelStates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserChannelStates").finish_non_exhaustive()
    }
}

impl UserChannelStates {
    /// The states `states` keeps, of the channels in `channels`, whose messages lie in
    /// `histories`.
    pub fn new(
        states: Arc<dyn StateStore>,
        channels: Arc<dyn EntityStore<Channel>>,
        histories: Arc<dyn HistoryStore>,
    ) -> Self {
        Self { states, channels, histories, controllers: LiveRegistry::default() }
    }

    /// The controller of the state of `user` in `channel`: the one that lives, or one loaded.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `ctx` is not the user's own; whatever the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        user: UserId,
        channel: ChannelId,
    ) -> StoreResult<Arc<UserChannelStateController>> {
        Self::require_own(ctx, user, channel)?;
        let load = || {
            let states = Arc::clone(&self.states);
            let channels = Arc::clone(&self.channels);
            let histories = Arc::clone(&self.histories);
            UserChannelStateController::load(user, channel, states, channels, histories)
        };
        self.controllers.get_or_load((user, channel), load).await
    }

    /// What `read` reads of the state of `user` in `channel`.
    ///
    /// It is read of the controller that lives, once a change under way is stored, else as stored;
    /// a user without a state in the channel has an empty one. Keeps no controller and writes
    /// nothing.
    ///
    /// # Errors
    /// As `controller`.
    pub async fn read<R>(
        &self,
        ctx: &SecurityContext,
        user: UserId,
        channel: ChannelId,
        read: impl FnOnce(&UserChannelState) -> R,
    ) -> StoreResult<R> {
        Self::require_own(ctx, user, channel)?;
        if let Some(live) = self.controllers.live(&(user, channel)).await {
            return Ok(live.read(read).await);
        }
        let stored = self.states.get::<UserChannelState>((user, channel)).await?;
        Ok(read(&stored.unwrap_or_default()))
    }

    /// Nothing if `ctx` is the own context of `user`. The state has no attributes a policy could
    /// decide by, so it is the user's alone.
    ///
    /// # Errors
    /// `StoreError::NotFound` for anyone else, as for a state that does not exist.
    fn require_own(ctx: &SecurityContext, user: UserId, channel: ChannelId) -> StoreResult<()> {
        if ctx.caller_id == ActorId::User(user) {
            return Ok(());
        }
        let id = format!("{user} in channel {channel}");
        Err(StoreError::NotFound { entity: UserChannelState::KIND.name(), id })
    }
}

/// The one writer of a user's state in a channel in this instance: up to where they read each of
/// its threads.
///
/// It writes whether the channel runs or not, and whether the user takes part in it or only reads
/// it. `UserChannelStates::controller` hands it out, live while it is used and loaded anew after.
#[derive(Debug)]
pub struct UserChannelStateController {
    user: UserId,
    channel: ChannelId,
    state: LiveState<UserChannelState>,
    /// Where the channel is reached, as the user reads it.
    channels: Arc<dyn EntityStore<Channel>>,
    /// Where a message they mark read is found, as they see it.
    histories: Arc<dyn HistoryStore>,
}

impl UserChannelStateController {
    /// The state of `user` in `channel`, as `states` keeps it - an empty one, not stored, while it
    /// keeps none; the channel reached in `channels`, its messages in `histories`.
    /// `UserChannelStates` keeps one per user and channel.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn load(
        user: UserId,
        channel: ChannelId,
        states: Arc<dyn StateStore>,
        channels: Arc<dyn EntityStore<Channel>>,
        histories: Arc<dyn HistoryStore>,
    ) -> StoreResult<Self> {
        let state = states.get((user, channel)).await?.unwrap_or_default();
        let state = LiveState::new((user, channel), state, states);
        Ok(Self { user, channel, state, channels, histories })
    }

    /// What `read` reads of the state as it stands, once a change under way is stored.
    pub async fn read<R>(&self, read: impl FnOnce(&UserChannelState) -> R) -> R {
        self.state.read(read).await
    }

    /// Marks the thread `thread` of the channel, its line or another, read by the user up to
    /// message `message_id`, the newest of someone else they were shown in its view.
    ///
    /// The channel lies in session `session_id` and is reached as `ctx`, the user's own context,
    /// reads it: the store asks whether they may read it and are cleared for it. The message must
    /// be one of its history they see, from where the history they may read begins; for a thread
    /// other than the line, one said in it. The mark only moves forward: a message before it
    /// changes nothing.
    ///
    /// # Errors
    /// `StoreError::NotFound` for a channel `ctx` does not reach in the session and for a message
    /// the user does not see there; `Validation` for a context not the user's; otherwise whatever
    /// the stores report. Nothing is changed then: a mark that cannot be stored is not moved.
    pub async fn mark_read(
        &self,
        ctx: &SecurityContext,
        session_id: SessionId,
        thread: ThreadId,
        message_id: MessageId,
    ) -> StoreResult<()> {
        let reader = ActorId::User(self.user);
        if ctx.caller_id != reader {
            return Err(StoreError::Validation(format!(
                "only user {} marks what they read",
                self.user
            )));
        }
        let channel = self.channels.get(ctx, self.channel).await?;
        if channel.session_id != session_id {
            return Err(StoreError::NotFound { entity: "channel", id: self.channel.to_string() });
        }
        let not_seen = || StoreError::NotFound { entity: "message", id: message_id.to_string() };
        let (position, said) = self
            .histories
            .said(self.channel, &Reader::participant(reader, Takes::Channel), message_id)
            .await?
            .ok_or_else(not_seen)?;
        // The line's view shows messages of other threads too; another thread's, its own alone.
        if thread != ThreadId::line(self.channel) && said.thread() != Some(thread) {
            return Err(not_seen());
        }
        let mut state = self.state.write().await;
        let before = UserChannelState::clone(&state);
        if !state.read_up_to(thread, ReadMark { position, message: message_id }) {
            return Ok(());
        }
        if let Err(e) = state.store().await {
            *state = before;
            return Err(e);
        }
        debug!(user = %self.user, channel = %self.channel, "Read up to message {}", message_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestKernel;
    use caelumora_domain::chain::Position;

    /// What user `user` does.
    fn acting(user: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(user))
    }

    /// A user's state in a channel is had and read by that user alone; anyone else finds none, the
    /// kernel itself included.
    #[tokio::test]
    async fn a_users_state_in_a_channel_is_that_users_alone() {
        let kernel = TestKernel::default().build();
        let states = kernel.user_channel_states();
        let (user, channel) = (UserId::new(), ChannelId::new());
        let themselves = acting(user);
        assert!(states.controller(&themselves, user, channel).await.is_ok(), "theirs to have");
        assert!(states.read(&themselves, user, channel, |_| ()).await.is_ok(), "theirs to read");

        for other in [acting(UserId::new()), SecurityContext::system()] {
            let had = states.controller(&other, user, channel).await.map(drop);
            assert!(matches!(had, Err(StoreError::NotFound { .. })), "had by another: {had:?}");
            let read = states.read(&other, user, channel, |_| ()).await;
            assert!(matches!(read, Err(StoreError::NotFound { .. })), "read by another: {read:?}");
        }
    }

    /// What is read of a user's state in a channel is the controller's where one lives, even where
    /// the store holds another, written past it, and else as stored; reading keeps no controller.
    #[tokio::test]
    async fn a_users_state_in_a_channel_is_read_of_its_controller_where_one_lives() {
        let kernel = TestKernel::default().build();
        let (states, store) = (kernel.user_channel_states(), kernel.state_store());
        let (user, channel) = (UserId::new(), ChannelId::new());
        let (themselves, line) = (acting(user), ThreadId::line(channel));
        let last_read = || {
            let read = |state: &UserChannelState| state.read_in(line).map(|mark| mark.message);
            states.read(&themselves, user, channel, read)
        };
        let marked = |message| {
            let mut state = UserChannelState::default();
            state.read_up_to(line, ReadMark { position: Position::START.next(), message });
            state
        };
        let (first, second) = (MessageId::new(), MessageId::new());
        store.put((user, channel), &mut marked(first)).await.unwrap();

        let live = states.controller(&themselves, user, channel).await.unwrap();
        store.put((user, channel), &mut marked(second)).await.unwrap();
        let of_live = last_read().await.unwrap();
        assert_eq!(of_live, Some(first), "the controller's, not what was written past it");
        drop(live);
        assert_eq!(last_read().await.unwrap(), Some(second), "as stored once none lives");
        let third = MessageId::new();
        store.put((user, channel), &mut marked(third)).await.unwrap();
        assert_eq!(last_read().await.unwrap(), Some(third), "reading kept no controller");
    }
}
