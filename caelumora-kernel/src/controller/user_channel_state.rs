//! `UserChannelStateController`: the one writer of a user's state in a channel - up to where they
//! read each of its threads (issues 404, 595, 658).

use super::state::LiveState;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ChannelId, ThreadId};
use caelumora_domain::history::{Reader, Takes};
use caelumora_domain::message::MessageId;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::user::{ReadMark, UserChannelState, UserId};
use caelumora_security::SecurityContext;
use caelumora_store::history::HistoryStore;
use caelumora_store::{EntityStore, StateStore};
use std::sync::Arc;
use tracing::debug;

/// The one writer of a user's state in a channel in this instance (issue 658): up to where they
/// read each of its threads (issues 404, 595) - whether the channel runs or not, and whether they
/// take part in it or only read it. Held live per process
/// (`ControllerManager::user_channel_state_controller`) while it is used, and loaded anew after.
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
    /// keeps none; the channel reached in `channels`, its messages in `histories`. Made by the
    /// `ControllerManager`, which keeps one per user and channel.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(super) async fn load(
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
    pub(crate) async fn read<R>(&self, read: impl FnOnce(&UserChannelState) -> R) -> R {
        self.state.read(read).await
    }

    /// Marks the thread `thread` of the channel, of session `session_id` - its line, or another
    /// (issue 595) - read by the user up to message `message_id` (issue 404), on behalf of `ctx`,
    /// the user's own: the newest message of someone else they were shown in its view. The channel
    /// is reached as `ctx` reads it - the store asks whether they may read it and are cleared for
    /// it -, and the message must be one of its history they see, from where their view of it
    /// begins - of a thread other than the line, said in it. The mark only moves forward: a message
    /// before it changes nothing.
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
