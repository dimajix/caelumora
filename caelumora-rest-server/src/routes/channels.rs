//! Channels in the API: making, reading, changing, deleting and restoring them, following them
//! live, and what is done in them - their participants, messages, commands, approvals and
//! questions.

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::error::{Json, Path, Query};
use crate::routes::{change_error, channel_response, channel_view, open_channel, views};
use crate::sse::{bounded_by_token, data_event, named_event};
use crate::state::AppState;
use axum::response::sse::Event;
use axum::response::{IntoResponse, Response, Sse};
use axum::{extract::State, http::StatusCode};
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::{moderation_components, ChannelId, ThreadId, ThreadOrigin};
use caelumora_domain::command::CommandVisibility;
use caelumora_domain::confidentiality::{Classification, LabelCauses};
use caelumora_domain::context::{ContextItem, KnowledgeRef, KnowledgeSource};
use caelumora_domain::inquiry::{InquiryId, InquiryReply};
use caelumora_domain::message::{Message, MessageId, TokenUsage};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::query::Filter;
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::Detail;
use caelumora_domain::value::name::Name;
use caelumora_kernel::actor::user::{ChannelWatch, Lagged, UserActor};
use caelumora_kernel::actor::Shown;
use caelumora_kernel::channel::{ChannelLoop, ThreadSpec};
use caelumora_kernel::procedure::channel::{Create, Delete, Reclassify, Restore};
use caelumora_kernel::procedure::participant::{LetGo, LetGoFromThread, TakeIn, TakeIntoThread};
use caelumora_kernel::procedure::thread;
use caelumora_kernel::session::ChannelSpec;
use caelumora_kernel::view::{Reached, SessionView, Views};
use caelumora_rest_api::actor::ActorPath;
use caelumora_rest_api::channel::{
    AddParticipantRequest, ChannelParticipantResponse, ChannelResponse, ChannelSnapshot,
    CommandReplyResponse, CreateChannelRequest, ExecuteCommandRequest, MessageRequest,
    OpenThreadRequest, ReadRequest, ThreadParticipantRequest, ThreadResponse, TurnRequest,
};
use caelumora_rest_api::context::{
    AgentComponentsResponse, AgentToolsResponse, KnowledgeRefResponse, MessageContextResponse,
    SeenItemResponse,
};
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::history::{HistoryMessageResponse, HistoryPageResponse, HistoryQuery};
use caelumora_rest_api::session::PurposeRequest;
use caelumora_rest_api::stream::StreamOptions;
use futures::stream::{self, Stream, StreamExt};
use std::convert::Infallible;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tracing::field;
use tracing::Span;

/// The channels of the session the user may read - or, with
/// `?deleted=true`, those deleted from it they may read as such (issue 164).
pub(super) async fn list_channels(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    // Only the channels the user may read (issue 70), as they see them
    // (issue 80).
    let session = views(&state, &user).session(session_id).await?;
    if options.deleted {
        let deleted = session.deleted_channels().await?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    let mut channels: Vec<ChannelResponse> = Vec::new();
    for channel in session.channels().await {
        channels.push(
            channel.snapshot(Detail::PARTICIPANTS | Detail::UNREAD | Detail::WAITING).await.into(),
        );
    }
    Ok(Json(channels).into_response())
}

/// Restores a channel deleted from the session (issue 164) - starting it again where the session
/// runs - and answers it as `GET` does. Only who may change the session and restore the channel
/// may.
pub(super) async fn restore_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<Json<ChannelResponse>, ApiError> {
    let context = user.security_context();
    let restoring = Restore::new(&context, session_id, channel_id);
    state.kernel.procedures().run(restoring).await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Creates a channel in the session (issue 09), running it where the session runs. Only who may
/// change the session may do it.
pub(super) async fn create_channel(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<CreateChannelRequest>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let context = user.security_context();
    let mut spec = ChannelSpec {
        components: moderation_components(
            payload.moderator.as_deref(),
            payload.responder_policy.as_deref(),
        ),
        participants: payload.participants,
        language: payload.language,
        internal_actors: payload.internal_actors,
        ..ChannelSpec::new(payload.name)
    };
    if let Some(classification) = payload.classification {
        spec.classification = classification;
    }
    if let Some(uses) = payload.uses_workspace {
        spec.uses_workspace = uses;
    }
    let creating = Create::new(&context, session_id, spec);
    let channel_id = state.kernel.procedures().run(creating).await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Deletes a channel of the session, with its history (issue 09), stopping it where the session
/// runs.
pub(super) async fn delete_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let deleting = Delete::new(&context, session_id, channel_id);
    match state.kernel.procedures().run(deleting).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "channel_not_found",
            format!("Session {session_id} has no channel {channel_id}"),
        )),
    }
}

pub(super) async fn get_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<Json<ChannelResponse>, ApiError> {
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// How many items of its history a snapshot carries: the end of the
/// conversation, which is what a client needs to show it. Everything older
/// is fetched over REST (`GET .../history`), from the snapshot's `earlier`
/// on.
const SNAPSHOT_ITEMS: usize = 20;

/// A page of the history of the channel, as the user may see it (issues 46, 218): its messages and
/// how turns ended (issue 258), oldest first - the last ones, or those before `?before=`; what the
/// view of the thread `?thread=`, or else of the line, shows the user (`Filter::shown_in`, issues
/// 557, 595); with `?attachments=true`, the messages carrying attachments alone (issue 509).
pub(super) async fn get_channel_history(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    Query(query): Query<HistoryQuery>,
    user: AuthenticatedUser,
) -> Result<Json<HistoryPageResponse<Message>>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let line = ThreadId::line(channel_id);
    let shown = Filter::shown_in(query.thread.unwrap_or(line), line, ActorId::User(user.id));
    let filter = Filter::all_given([Some(shown), query.filter()]);
    let page = channel.history_page_of(query.before, query.limit(), filter).await?;
    Ok(Json(HistoryPageResponse::of(page, |message, _| message)))
}

/// Marks the channel's line read by the user up to the message the body names (issue 404): the
/// newest message of someone else they were shown. `204`; a message before the one marked changes
/// nothing. Answers `404 channel_not_found` for a channel they do not read and `message_not_found`
/// for a message they do not see in it. Kept by the controller of the user's state in the channel,
/// without starting the session.
pub(super) async fn mark_read(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<ReadRequest>,
) -> Result<StatusCode, ApiError> {
    let controllers = state.kernel.controller_manager();
    let context = user.security_context();
    let controller =
        controllers.user_channel_state_controller(&context, user.id, channel_id).await?;
    let line = ThreadId::line(channel_id);
    controller.mark_read(&context, session_id, line, payload.message_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Marks the thread `tid` of the channel read by the user up to a message of it (issue 595), as
/// `mark_read` marks the line: `404 message_not_found` for a message they do not see said in it.
pub(super) async fn mark_thread_read(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread)): Path<(SessionId, ChannelId, ThreadId)>,
    user: AuthenticatedUser,
    Json(payload): Json<ReadRequest>,
) -> Result<StatusCode, ApiError> {
    let controllers = state.kernel.controller_manager();
    let context = user.security_context();
    let controller =
        controllers.user_channel_state_controller(&context, user.id, channel_id).await?;
    controller.mark_read(&context, session_id, thread, payload.message_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The message `mid` of the channel as it stands (issue 218), if the user
/// sees it in the history - what a client reads back after a change of it
/// was not let in.
pub(super) async fn get_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, message_id)): Path<(SessionId, ChannelId, MessageId)>,
    user: AuthenticatedUser,
) -> Result<Json<Message>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    Ok(Json(channel.message(message_id).await?))
}

/// Follows a channel live (issues 104, 386): only as one of its
/// participants, through the user's own actor - and across its stops,
/// without starting it: nothing new is said in a channel that does not run,
/// and whoever acts in it starts it. The stream carries what the user's
/// actor shows; where a run of it begins and ends, the stream starts again
/// from the channel's state - with a snapshot, if asked for, or else
/// `started` and `stopped`. It ends when the user is no longer a
/// participant - they left, or the channel or its session was deleted
/// while it ran.
pub(super) async fn join_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    Query(options): Query<StreamOptions>,
    user: AuthenticatedUser,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let views = views(&state, &user);
    let channel = views.channel(session_id, channel_id).await?;
    let watch = channel.user_follow().await?.ok_or_else(|| not_a_participant(channel_id))?;
    let follower = ChannelFollower {
        views,
        session_id,
        channel_id,
        watch,
        with_snapshot: options.snapshot,
        shutdown: state.shutdown.clone(),
    };
    // Read after the watch began, so that nothing is lost in between; what
    // is in both, clients drop by message id.
    let first = if follower.with_snapshot { follower.snapshot().await } else { None };
    Ok(Sse::new(bounded_by_token(
        &user,
        stream::iter(first.map(Ok)).chain(stream::unfold(follower, ChannelFollower::next)),
    )))
}

/// The stream of `join_channel` after its snapshot (issue 386): what the
/// user's actor shows, each run of it begun and ended with the channel as
/// it then is.
struct ChannelFollower {
    /// The views in the name of the user who follows the channel.
    views: Views,
    session_id: SessionId,
    channel_id: ChannelId,
    watch: ChannelWatch,
    with_snapshot: bool,
    /// Cancelled as the server shuts down (issue 297).
    shutdown: CancellationToken,
}

impl ChannelFollower {
    /// The next event of the stream and the follower after it; `None` once
    /// the user no longer follows the channel, or the server shuts down -
    /// after what the user's actor showed before, the end of its run among
    /// it, so that the stream ends with the channel's state as it stopped
    /// (issue 297).
    async fn next(mut self) -> Option<(Result<Event, Infallible>, Self)> {
        let shown = tokio::select! {
            biased;
            shown = self.watch.next() => shown,
            () = self.shutdown.cancelled() => return None,
        };
        let event = match shown {
            Ok(Shown::Envelope(envelope)) => data_event(&envelope),
            Ok(Shown::Started) => self.anew("started").await?,
            Ok(Shown::Ended) => self.anew("stopped").await?,
            Err(Lagged(lost)) => {
                tracing::warn!(
                    "SSE client of channel {} fell behind and lost {} events",
                    self.channel_id,
                    lost
                );
                let resynced = if self.with_snapshot { self.snapshot().await } else { None };
                resynced
                    .unwrap_or_else(|| Event::default().comment(format!("{} events lost", lost)))
            }
        };
        Some((Ok(event), self))
    }

    /// What begins the stream anew where a run of the user's actor began or
    /// ended: the snapshot if the client asked for snapshots, else `marker`;
    /// `None` if the user no longer takes part in the channel, or cannot
    /// reach it.
    async fn anew(&self, marker: &'static str) -> Option<Event> {
        if !self.views.listed_in(self.session_id, self.channel_id).await {
            return None;
        }
        match self.with_snapshot {
            true => self.snapshot().await,
            false => Some(Event::default().event(marker).data("")),
        }
    }

    /// The channel's snapshot as a named event, as it is now (issue 34); `None` if the channel
    /// cannot be described to the user any more - deleted, or no longer theirs to read - in which
    /// case the stream ends.
    async fn snapshot(&self) -> Option<Event> {
        let view = match self.views.channel(self.session_id, self.channel_id).await {
            Ok(view) => view,
            Err(e) => {
                tracing::warn!(
                    "Cannot describe channel {} for its snapshot: {:#}",
                    self.channel_id,
                    e
                );
                return None;
            }
        };
        let page = match view.history_page(None, SNAPSHOT_ITEMS).await {
            Ok(page) => page,
            Err(e) => {
                tracing::warn!(
                    "Cannot read the history of channel {} for its snapshot: {:#}",
                    self.channel_id,
                    e
                );
                return None;
            }
        };
        // The conversation can be shown without what of it cannot be read.
        let channel = view
            .snapshot(
                Detail::PARTICIPANTS
                    | Detail::USAGE
                    | Detail::INQUIRIES
                    | Detail::BRIEFING
                    | Detail::UNREAD
                    | Detail::THREADS,
            )
            .await;
        let history = HistoryPageResponse::of(page, |message, _| message);
        Some(named_event("snapshot", &ChannelSnapshot::of(channel, history)))
    }
}

/// Adds a user or agent to the channel (issue 46), with as much of its
/// history as the request grants - one not in the session yet to the
/// session, too (issue 221). Only who may change the session and the
/// channel may do it.
pub(super) async fn add_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<AddParticipantRequest>,
) -> Result<Json<ChannelResponse>, ApiError> {
    // Through the session: one not in it yet is taken into it, too (issue 221).
    let context = user.security_context();
    let into = Some((channel_id, payload.history));
    let adding = TakeIn::added(&context, session_id, payload.participant, into);
    state.kernel.procedures().run(adding).await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// One participant of the channel, with who it is (issue 244) - not with what its model calls
/// used, which would read its whole state for it: that is `get_participant_usage`.
pub(super) async fn get_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<Json<ChannelParticipantResponse>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let participant = channel.participant(actor_id).await?.snapshot(Detail::PROFILE).await;
    ChannelParticipantResponse::of(participant).map(Json).ok_or_else(|| {
        let actor = ActorPath(actor_id);
        ApiError::not_found(
            "actor_not_found",
            format!("Actor {actor} is not in channel {channel_id}"),
        )
    })
}

/// What one participant's model calls in the channel used (issues 209, 573), as its state holds
/// it - what a client reads again when an agent's turn ends or an activity of its own, such as
/// compacting its context, finishes, instead of the whole participant, whose other fields ask
/// more. `null` for a participant that is no agent, for one whose calls report no tokens, and
/// before its first call; a state that cannot be read is an error.
pub(super) async fn get_participant_usage(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<Json<Option<TokenUsage>>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    Ok(Json(channel.participant(actor_id).await?.usage().await?))
}

/// Removes the user or agent `aid` from the channel (issue 46). Only who may change the channel
/// may do it; who removes themselves leaves it, asked as leaving (`Exit::removing`, issue 679).
pub(super) async fn remove_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(participant))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let from = Some(channel_id);
    let removing = LetGo::removed(&context, session_id, participant, from);
    state.kernel.procedures().run(removing).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes participant `aid` - the authenticated user, or an agent of theirs - out of the channel by
/// their own act (issue 562), without the right to change it (`LetGo::leaving`).
pub(super) async fn leave(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(participant))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let from = Some(channel_id);
    let leaving = LetGo::leaving(&context, session_id, participant, from);
    state.kernel.procedures().run(leaving).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes participant `participant` of the channel into its thread `tid` as well (issue 602). Only
/// who may change the channel may do it.
pub(super) async fn add_thread_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread)): Path<(SessionId, ChannelId, ThreadId)>,
    user: AuthenticatedUser,
    Json(payload): Json<ThreadParticipantRequest>,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let participant = payload.participant;
    let adding = TakeIntoThread::added(&context, session_id, channel_id, thread, participant);
    state.kernel.procedures().run(adding).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Lets participant `aid` go from the thread `tid` of the channel alone (issue 602), staying in its
/// other threads. Only who may change the channel may do it; who removes themselves leaves it,
/// asked as leaving (`Exit::removing`, issue 679).
pub(super) async fn remove_thread_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread, ActorPath(participant))): Path<(
        SessionId,
        ChannelId,
        ThreadId,
        ActorPath,
    )>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let removing = LetGoFromThread::removed(&context, session_id, channel_id, thread, participant);
    state.kernel.procedures().run(removing).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes participant `aid` - the authenticated user, or an agent of theirs - into the thread `tid`
/// of the channel by their own act (issue 602).
pub(super) async fn join_thread(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread, ActorPath(participant))): Path<(
        SessionId,
        ChannelId,
        ThreadId,
        ActorPath,
    )>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let joining = TakeIntoThread::joining(&context, session_id, channel_id, thread, participant);
    state.kernel.procedures().run(joining).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes participant `aid` - the authenticated user, or an agent of theirs - out of the thread
/// `tid` of the channel by their own act (issue 602), staying in its other threads.
pub(super) async fn leave_thread(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread, ActorPath(participant))): Path<(
        SessionId,
        ChannelId,
        ThreadId,
        ActorPath,
    )>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let leaving = LetGoFromThread::leaving(&context, session_id, channel_id, thread, participant);
    state.kernel.procedures().run(leaving).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Writes a message of the user into the channel, in the thread the body names - the line if none
/// (issue 602) -, as the user's actor sends it (`UserActor::send_message`). It fails at once where
/// the user may say nothing in that thread (issue 690): one closed or not the channel's, or one
/// whose circle is closed to them.
pub(super) async fn send_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<MessageRequest>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor
        .send_message(payload.thread, payload.content, payload.classification, payload.attachments)
        .await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

/// Modifies the authenticated user's message `mid` (issue 234): it reads as `content` from now on,
/// in its place, with the attachments named (issue 282). Answered once it is on its way: whether it
/// can be changed the channel decides as it admits it, and a rejection comes on the stream
/// (`EventRejected`, issue 567); otherwise the stream shows it as `MessageModified`. A message
/// not there, another's, or an attachment that is neither the message's as it stands nor an upload
/// of the user's for the channel fails at once.
pub(super) async fn modify_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, message_id)): Path<(SessionId, ChannelId, MessageId)>,
    user: AuthenticatedUser,
    Json(payload): Json<MessageRequest>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor
        .modify_message(message_id, payload.content, payload.classification, payload.attachments)
        .await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

/// Asks the agent that said message `mid` to answer again instead of it (issue 234). Answered once
/// the request is on its way: whether it may be asked the channel decides as it admits it, and a
/// rejection comes on the stream (`EventRejected`, issue 567); whether the agent does is its own to
/// decide, and the stream shows its answer as `RetryAccepted` - followed by the message taken back
/// and the new answer - or `RetryRefused` with the reason.
pub(super) async fn retry_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, message_id)): Path<(SessionId, ChannelId, MessageId)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor.request_retry(message_id).await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

/// Asks participant `aid`, an agent, to answer again instead of its answer under way, the turn the
/// body names (issue 235), or anew after its last turn given up (issue 259), in the thread that
/// turn runs or ran in (issue 602). Answered once the request is on its way: whether the turn is
/// either the channel decides as it admits it, and a rejection comes on the stream
/// (`EventRejected`); otherwise the channel ends a turn under way as it delivers the request, and
/// the stream shows `RetryAccepted` and the new answer.
pub(super) async fn retry_turn(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(participant))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
    Json(payload): Json<TurnRequest>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor.request_retry_of_turn(participant, payload.turn_id).await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

/// Takes the authenticated user's message `mid` back (issue 234): it stays in its place without
/// what it said, and the agents are no longer given it - not a deletion. Answered once it is on its
/// way: whether it can be taken back the channel decides as it admits it, and a rejection comes on
/// the stream (`EventRejected`, issue 567); otherwise the stream shows it as `MessageRevoked`.
pub(super) async fn revoke_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, message_id)): Path<(SessionId, ChannelId, MessageId)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor.revoke_message(message_id).await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::NO_CONTENT)
}

/// The actor the authenticated user acts through in `channel` (issue 30).
///
/// Whoever writes or approves does so in their own name, so someone who is
/// not a participant of the channel has no actor here and is refused.
fn user_actor_of(
    channel: &ChannelLoop,
    user: &AuthenticatedUser,
) -> Result<Arc<UserActor>, ApiError> {
    channel.user_actor(user.id).ok_or_else(|| not_a_participant(channel.id()))
}

/// What a user is answered who acts as a participant of channel `id`
/// without being one.
fn not_a_participant(id: ChannelId) -> ApiError {
    ApiError::forbidden("not_a_participant", format!("You are not a participant of channel {}", id))
}

/// Ends the turn of every agent in the channel - an operation on the
/// channel, like renaming it, not an act of taking part: whoever the policy
/// lets cancel it may (`CancelChannel`, checked by the channel).
pub(super) async fn cancel_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel.cancel(&user.security_context(), None).await?;
    Ok(StatusCode::OK)
}

/// Opens a thread at the message `message` of the channel's line (issue 595), its circle open, with
/// the user and the agents of theirs among `founders` as its founders: what opening a thread asks
/// (`OpenThreadChannel`, the message said there) and taking each founder in. At the line alone,
/// since no frontend offers more yet: the kernel lets a person branch at any thread (issue 649).
/// Answers `201` with the thread as the channel lists it.
pub(super) async fn open_thread(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<OpenThreadRequest>,
) -> Result<(StatusCode, Json<ThreadResponse>), ApiError> {
    let context = user.security_context();
    let origin = ThreadOrigin { thread: ThreadId::line(channel_id), message: payload.message };
    let founders = [vec![context.caller_id], payload.founders].concat();
    let spec = ThreadSpec { founders, ..ThreadSpec::new(origin) };
    let opening = thread::Open::new(&context, session_id, channel_id, spec);
    let id = state.kernel.procedures().run(opening).await?;
    // As the channel lists it, read back as a channel made is.
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let snapshot = channel.snapshot(Detail::THREADS | Detail::UNREAD).await;
    let listed = snapshot.threads.into_iter().find(|t| t.id == id);
    let thread = listed.ok_or_else(|| {
        ApiError::not_found("thread_not_found", format!("Thread {id} is no longer open"))
    })?;
    Ok((StatusCode::CREATED, Json(ThreadResponse::from(thread))))
}

/// Ends the turns under way in the thread `tid` of the channel and keeps it quiet (issue 595) -
/// running there or set aside there waiting for a person -, the other threads going on: under the
/// permission of cancelling the channel, of which a thread is part (`CancelChannel`, checked by the
/// channel). `404 thread_not_found` for a thread that is not open.
pub(super) async fn cancel_thread(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, thread)): Path<(SessionId, ChannelId, ThreadId)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel.cancel(&user.security_context(), Some(thread)).await?;
    Ok(StatusCode::OK)
}

/// Ends the turn of one participant of the channel (issue 235), under the
/// same permission as cancelling the channel (`CancelChannel`, checked by
/// the channel). The others go on, and the channel stays answering.
pub(super) async fn cancel_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(participant))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel.cancel_actor(&user.security_context(), participant).await?;
    Ok(StatusCode::OK)
}

/// Interrupts the tool call `call_id` of participant `aid`, an agent, in the
/// turn the body names, alone (issue 276): the call is answered as
/// interrupted and the agent's turn goes on. Under the same permission as
/// cancelling the channel (`CancelChannel`, checked by the channel). A call
/// that does not run, or no longer, is `409 tool_call_not_running`.
pub(super) async fn interrupt_tool_call(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(participant), call_id)): Path<(
        SessionId,
        ChannelId,
        ActorPath,
        String,
    )>,
    user: AuthenticatedUser,
    Json(payload): Json<TurnRequest>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel
        .interrupt_tool_call(&user.security_context(), participant, payload.turn_id, &call_id)
        .await?;
    Ok(StatusCode::OK)
}

/// Reclassifies the channel (issue 133): only its owner. Lowering it
/// releases what is in it. Answers with the channel as the user sees it now.
pub(super) async fn reclassify_channel(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(classification): Json<Classification>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let context = user.security_context();
    let reclassifying = Reclassify::new(&context, session_id, channel_id, classification);
    state.kernel.procedures().run(reclassifying).await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Has the channel's conversation held in the language the body names - a
/// BCP 47 tag such as `"de"` - or in none in particular (`null`, issue
/// 56): whoever may change the channel. Its agents are told from their next
/// turn on. Answers with the channel as the user sees it now.
pub(super) async fn set_channel_language(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(language): Json<Option<String>>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let context = user.security_context();
    let changing = channel.controller().set_language(&context, language.as_deref());
    changing.await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Sets what the channel restricts of the tool calls made in it (issue 13):
/// rules that ask or deny, replacing those it had - whoever may change the
/// channel. Answers `400 invalid_rule` for a rule that would allow, is
/// narrower than the channel or cannot be matched, and otherwise the
/// channel as the user sees it now.
pub(super) async fn update_channel_approval_rules(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(rules): Json<Vec<ApprovalRule>>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel
        .controller()
        .set_approval_rules(&user.security_context(), rules)
        .await
        .map_err(|e| change_error(e.into(), "invalid_rule"))?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Says what the channel is for (issue 245): its summary and briefing,
/// `null` or empty to remove one - whoever may change the channel. Its
/// agents are told from their next turn on. Answers `400 invalid_value` for
/// one that does not fit, and otherwise the channel as the user sees it now.
pub(super) async fn update_channel_purpose(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<PurposeRequest>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    channel
        .controller()
        .set_purpose(
            &user.security_context(),
            payload.summary.as_deref(),
            payload.briefing.as_deref(),
        )
        .await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Reclassifies a message of the channel (issues 133, 239): its author or the channel's owner,
/// never above the channel - as a participant, through their actor, as every change to a message.
/// Answered once it is on its way: whether it may be the channel decides as it admits it, and a
/// rejection comes on the stream (`EventRejected`, issue 567); otherwise the stream shows it as
/// `MessageReclassified`.
pub(super) async fn reclassify_message(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, message_id)): Path<(SessionId, ChannelId, MessageId)>,
    user: AuthenticatedUser,
    Json(classification): Json<Classification>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor.reclassify_message(message_id, classification).await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

/// The commands the authenticated user may see in the channel, for
/// completion (issue 28).
pub(super) async fn list_commands(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<OperationDescription>>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    Ok(Json(user_actor.visible_commands().await))
}

/// Runs a user command in the channel (issue 28), in the thread the body names - the line if none
/// (issue 602) -, which fails at once where that thread is closed or not the channel's (issue
/// 690). Commands are recognised by the client - a message that starts with a slash is sent
/// here instead of to `messages` - and never enter the conversation.
pub(super) async fn execute_command(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(payload): Json<ExecuteCommandRequest>,
) -> Result<Json<CommandReplyResponse>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let reply = user_actor.execute_command(payload.thread, &payload.line).await?;
    // An answer for the whole channel reaches this client on the channel's
    // stream, like everybody else; returning it here as well would show it twice.
    let output = reply.output.filter(|_| reply.visibility == CommandVisibility::Private);
    Ok(Json(CommandReplyResponse { command: reply.command, output, span_id: reply.span_id }))
}

/// What the actor `aid` saw when it produced message `mid` (issues 06, 47):
/// its context with the prompt parts where they were placed. The actor answers: only the agent that
/// produced a message has a context for it.
pub(super) async fn message_context(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id), message_id)): Path<(
        SessionId,
        ChannelId,
        ActorPath,
        MessageId,
    )>,
    user: AuthenticatedUser,
) -> Result<Json<MessageContextResponse>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let participant = channel.participant(actor_id).await?;
    let view = participant.context().await?;
    let seen = view.context_of(message_id).await?;
    // What set the message's label, of the parts classified (issue 170).
    let label = view.classification_of(message_id).await?.unwrap_or_default();
    let mut classified: Vec<&Classification> =
        seen.reference.frame.knowledge.iter().filter_map(|k| k.classification.as_ref()).collect();
    for item in &seen.items {
        match item {
            ContextItem::Prompt { classification, .. } => classified.extend(classification),
            ContextItem::Conversation { message } => {
                classified.extend(seen.reference.frame.profile.classifications_given(message))
            }
        }
    }
    let causes = LabelCauses::new(label, classified);
    let mut knowledge = Vec::with_capacity(seen.reference.frame.knowledge.len());
    for read in &seen.reference.frame.knowledge {
        knowledge.push(knowledge_response(channel.session(), read, &causes).await);
    }
    Ok(Json(MessageContextResponse {
        message_id,
        actor_id: participant.id(),
        transcript_digest: seen.reference.transcript,
        items: seen
            .items
            .into_iter()
            .map(|item| SeenItemResponse::of(item, &causes, &seen.reference.frame.profile))
            .collect(),
        knowledge,
        tools_digest: seen.reference.frame.tools,
        tool_sets: seen.tool_sets,
    }))
}

/// `knowledge` with the names of its channel and agent, as far as `session`
/// still has them, and whether it set the label of the message, which
/// `causes` tells.
async fn knowledge_response(
    session: &SessionView,
    knowledge: &KnowledgeRef,
    causes: &LabelCauses,
) -> KnowledgeRefResponse {
    // Named only if the viewer may read it - of this session or another
    // (issue 134) - and it is still there; by id alone otherwise.
    let reached =
        session.views().channel_of(knowledge.session, knowledge.channel).await.unwrap_or_else(
            |e| {
                tracing::warn!(
                    "Cannot reach channel {} of the knowledge read: {:#}",
                    knowledge.channel,
                    e
                );
                Reached::Never
            },
        );
    let channel_deleted = matches!(reached, Reached::Gone(_));
    let channel = reached.there();
    let (source, agent_id, digest, history_start) = match knowledge.source {
        KnowledgeSource::Actor { actor, kind, digest, .. } => {
            (kind.name(), Some(actor), digest, None)
        }
        KnowledgeSource::History { digest, from } => ("history", None, digest, from),
        KnowledgeSource::Entity { kind, digest, .. } => (kind.name(), None, digest, None),
    };
    let entity_id = match knowledge.source {
        KnowledgeSource::Entity { id, .. } => Some(id),
        _ => None,
    };
    let agent_name = match (agent_id, &channel) {
        (Some(id), Some(channel)) => {
            channel.participant(id).await.ok().and_then(|m| m.name().map(Name::to_string))
        }
        _ => None,
    };
    KnowledgeRefResponse {
        session_id: knowledge.session,
        channel_id: knowledge.channel,
        channel_name: channel.map(|c| c.name().to_string()),
        channel_deleted,
        source,
        entity_id,
        place: knowledge.source.place().map(str::to_string),
        agent_id,
        agent_name,
        digest,
        history_start,
        classification: knowledge.classification.clone(),
        sets_label: causes.set_by(knowledge.classification.as_ref()),
    }
}

/// A page of all that was offered to actor `aid` in the channel and what it said itself (issues
/// 207, 218), and how its turns ended (issue 258), oldest first - the last ones, or those before
/// `?before=` -, for whoever may read what it saw; of the thread `?thread=` if asked, with what
/// happens in the whole channel (issue 557); with `?attachments=true`, the messages carrying
/// attachments alone (issue 509). What a thread's delegate gave it to read stands as what it was
/// given (`Given`, issue 557), not twice.
pub(super) async fn agent_history(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id))): Path<(SessionId, ChannelId, ActorPath)>,
    Query(query): Query<HistoryQuery>,
    user: AuthenticatedUser,
) -> Result<Json<HistoryPageResponse<HistoryMessageResponse>>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let view = channel.participant(actor_id).await?.context().await?;
    let mut page = view.history_page_of(query.before, query.limit(), query.filter()).await?;
    page.items.retain(|item| !matches!(item.event, ActorEvent::GivenToRead { .. }));
    let heard: Vec<MessageId> =
        page.events().filter_map(|event| event.said().map(|m| m.id)).collect();
    let passed_on = view.in_transcript(&heard).await?;
    Ok(Json(HistoryPageResponse::of(page, |message, has_context| HistoryMessageResponse {
        has_context,
        in_transcript: passed_on.contains(&message.id),
        message,
    })))
}

/// The tools actor `aid` has now in the channel (issue 194), for whoever
/// may see them (`ReadAgentTools`).
pub(super) async fn agent_tools(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<Json<AgentToolsResponse>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let tool_sets = channel.participant(actor_id).await?.tool_sets().await?;
    Ok(Json(AgentToolsResponse { tool_sets }))
}

/// The components actor `aid` was built from in the channel, the bundles it includes resolved
/// (issue 270), for whoever may see them (`ReadComponentsAgent`).
pub(super) async fn agent_components(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, ActorPath(actor_id))): Path<(SessionId, ChannelId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<Json<AgentComponentsResponse>, ApiError> {
    let channel = channel_view(&state, &user, session_id, channel_id).await?;
    let components = channel.participant(actor_id).await?.components().await?;
    Ok(Json(AgentComponentsResponse { components }))
}

/// Answers the inquiry `iid` as the user (issues 165, 567, 648) with the reply the body gives
/// (`InquiryReply`): to an approval, whether they approve - naming it alone: which agent asked, and
/// whether the user may approve its calls, the approver tells, which holds the approval, and an
/// answer it does not count it refuses on the user's stream (`EventRefused`) -; to questions, the
/// responses, or that the user declines them. Answered `200` once the answer is on its way.
pub(super) async fn answer_inquiry(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, inquiry_id)): Path<(SessionId, ChannelId, InquiryId)>,
    user: AuthenticatedUser,
    Json(reply): Json<InquiryReply>,
) -> Result<StatusCode, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let user_actor = user_actor_of(&channel, &user)?;
    let span_id = user_actor.answer(inquiry_id, reply).await?;
    Span::current().record("span_id", field::display(span_id));
    Ok(StatusCode::OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::api;
    use crate::routes::testing::{
        login, read_until, send, session_of, state, state_with_alice_on_the_staff,
        stopped_session_of_alice, user_id,
    };
    use anyhow::Error;
    use axum::body::{to_bytes, Body, BodyDataStream};
    use axum::http::header::{CONTENT_TYPE, COOKIE};
    use axum::http::{Method, Request};
    use axum::Router;
    use caelumora_api::command::CommandError;
    use caelumora_api::reader::ViewError;
    use caelumora_domain::actor::{ActorEvent, Envelope, EventContext};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, AgentChannelState, AgentId};
    use caelumora_domain::channel::{ChannelState, Participant};
    use caelumora_domain::history::{Audience, Recorded};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::security::{Refused, SecurityAttributes};
    use caelumora_domain::store::Stored;
    use caelumora_kernel::channel::ChannelError;
    use caelumora_kernel::view::{AgentContextError, Viewer};
    use caelumora_security::{ActionType, SecurityContext, READ_CONTEXT};
    use caelumora_store::testing::stored_agent;
    use serde_json::{json, Value};
    use std::time::Duration;
    use tokio::time;
    use tower::ServiceExt;
    use uuid::Uuid;

    #[test]
    fn a_command_that_does_not_run_is_answered_with_what_the_user_did() {
        let status = |error: CommandError| ApiError::from(error).status();
        assert_eq!(status(CommandError::Unknown("x".to_string())), StatusCode::BAD_REQUEST);
        assert_eq!(status(CommandError::Empty), StatusCode::BAD_REQUEST);
        assert_eq!(
            status(CommandError::InvalidArguments {
                command: "x".to_string(),
                reason: "y".to_string()
            }),
            StatusCode::BAD_REQUEST
        );
        let refused = Refused { subject: "command", action: "ExecuteCommand(/x)".to_string() };
        assert_eq!(
            status(CommandError::Forbidden { command: "x".to_string(), refused: refused.clone() }),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(CommandError::PermissionDenied {
                command: "x".to_string(),
                reason: "y".to_string()
            }),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(CommandError::Failed { command: "x".to_string(), reason: "y".to_string() }),
            StatusCode::INTERNAL_SERVER_ERROR
        );

        let refused = Error::new(ChannelError::Forbidden {
            action: "waking the agents of",
            channel: ChannelId::default(),
            refused,
        });
        assert_eq!(ApiError::from(refused).status(), StatusCode::FORBIDDEN);
    }

    /// The stream of the channel, as whoever `cookie` logs in follows it.
    async fn follow(
        api: &Router,
        cookie: &str,
        session: SessionId,
        channel: ChannelId,
        snapshot: bool,
    ) -> BodyDataStream {
        let uri =
            format!("/sessions/{}/channels/{}/events?snapshot={snapshot}", session.0, channel.0);
        let response = api
            .clone()
            .oneshot(Request::get(uri).header(COOKIE, cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response.into_body().into_data_stream()
    }

    /// Whether channel `channel` of `session` runs.
    async fn runs(state: &AppState, session: SessionId, channel: ChannelId) -> bool {
        let views = state.kernel.views(Viewer::new(SecurityContext::system()));
        views.channel(session, channel).await.unwrap().running().is_some()
    }

    /// The page of a history `uri` names, as whoever `cookie` logs in reads it.
    async fn page_of(api: &Router, cookie: &str, uri: &str) -> Value {
        let (status, page) = send(api, cookie, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page
    }

    /// Has whoever `cookie` logs in say `text` in the line of `channel`, and answers its id once
    /// its history holds it - kept, before a stop would lose it on its way (issue 385).
    async fn say(
        api: &Router,
        cookie: &str,
        session: SessionId,
        channel: ChannelId,
        text: &str,
    ) -> Value {
        say_in(api, cookie, session, channel, None, text).await
    }

    /// As `say`, in the thread `thread` of `channel` - its line if none (issue 595).
    async fn say_in(
        api: &Router,
        cookie: &str,
        session: SessionId,
        channel: ChannelId,
        thread: Option<&Value>,
        text: &str,
    ) -> Value {
        let channel_uri = format!("/sessions/{}/channels/{}", session.0, channel.0);
        let messages = format!("{channel_uri}/messages");
        let said = Some(json!({ "content": text, "thread": thread }));
        let (status, _) = send(api, cookie, Method::POST, &messages, said).await;
        assert_eq!(status, StatusCode::OK);
        let history = match thread.and_then(Value::as_str) {
            Some(thread) => format!("{channel_uri}/history?thread={thread}"),
            None => format!("{channel_uri}/history"),
        };
        time::timeout(Duration::from_secs(5), async {
            loop {
                let page = page_of(api, cookie, &history).await;
                let items = page["items"].as_array().cloned().unwrap_or_default();
                let found = items.iter().find(|item| item.to_string().contains(text));
                if let Some(item) = found {
                    break item["said"]["id"].clone();
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("in the history")
    }

    /// Issue 386: following a channel that does not run does not start it;
    /// the stream waits for whoever acts in it - and shows what they said,
    /// after the channel's state -, follows it while it runs, starts from
    /// its state again when it stops, and ends once it is deleted.
    #[tokio::test]
    async fn a_stopped_channel_is_followed_without_being_started() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        let snapshots = |read: &str| read.matches("event: snapshot").count();

        let mut stream = follow(&api, &cookie, session, channel, true).await;
        let mut read = String::new();
        read_until(&mut stream, &mut read, |read| snapshots(read) == 1).await;
        assert!(!runs(&state, session, channel).await, "following starts nothing");

        say(&api, &cookie, session, channel, "hello there").await;
        let after = |read: &str, nth: usize| {
            read.split("event: snapshot").nth(nth).unwrap_or_default().to_string()
        };
        read_until(&mut stream, &mut read, |read| after(read, 2).contains("hello there")).await;
        assert!(
            runs(&state, session, channel).await,
            "whoever acts starts it, and is shown what they said after the state it started from"
        );

        // Seen at the stop, which only a stream following the actor sees.
        state.kernel.stop_session(&SecurityContext::system(), session).await.unwrap();
        read_until(&mut stream, &mut read, |read| snapshots(read) == 3).await;
        assert!(
            read.rsplit("event: snapshot").next().is_some_and(|last| last.contains("hello there")),
            "{read}"
        );
        assert!(!runs(&state, session, channel).await, "the stream does not start it again");

        state.kernel.open_session(&SecurityContext::system(), session).await.unwrap();
        read_until(&mut stream, &mut read, |read| snapshots(read) == 4).await;
        assert!(state.kernel.delete_session(&SecurityContext::system(), session).await.unwrap());
        let ended =
            time::timeout(Duration::from_secs(5), async { while stream.next().await.is_some() {} })
                .await;
        assert!(ended.is_ok(), "the stream of a deleted channel ends: {read}");
    }

    /// Issue 297: as the server shuts down, a channel's stream ends - after
    /// the channel's state as it stopped, which the client is left with.
    #[tokio::test]
    async fn a_stream_ends_at_a_shutdown_with_the_channels_state_as_it_stopped() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        state.kernel.open_session(&SecurityContext::system(), session).await.unwrap();
        let mut stream = follow(&api, &cookie, session, channel, true).await;
        let mut read = String::new();
        read_until(&mut stream, &mut read, |read| read.contains("event: snapshot")).await;

        state.kernel.shut_down_sessions().await;
        state.shutdown.cancel();
        let ended = time::timeout(Duration::from_secs(5), async {
            while let Some(chunk) = stream.next().await {
                read.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
            }
        })
        .await;
        assert!(ended.is_ok(), "the stream ends: {read}");
        assert_eq!(
            read.matches("event: snapshot").count(),
            2,
            "with the state as the channel stopped: {read}"
        );
    }

    /// Issue 386: a client without snapshots is told that the channel
    /// stopped and started.
    #[tokio::test]
    async fn a_stream_without_snapshots_says_when_the_channel_stops_and_starts() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        let mut stream = follow(&api, &cookie, session, channel, false).await;
        let mut read = String::new();
        read_until(&mut stream, &mut read, |read| read.contains("retry:")).await;

        state.kernel.open_session(&SecurityContext::system(), session).await.unwrap();
        read_until(&mut stream, &mut read, |read| read.contains("event: started")).await;
        state.kernel.stop_session(&SecurityContext::system(), session).await.unwrap();
        read_until(&mut stream, &mut read, |read| read.contains("event: stopped")).await;
        assert!(!read.contains("event: snapshot"), "{read}");
    }

    /// Issue 384: a malformed query string is answered as problem details,
    /// like a malformed body or path.
    #[tokio::test]
    async fn a_malformed_query_is_answered_as_problem_details() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        let uri = format!("/sessions/{}/channels/{}/history?limit=abc", session.0, channel.0);
        let response = api
            .oneshot(Request::get(uri).header(COOKIE, &cookie).body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[CONTENT_TYPE], "application/problem+json");
        let json: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(json["code"], "invalid_query");
        assert!(
            json["detail"].as_str().unwrap().contains("limit"),
            "the detail says what is wrong: {}",
            json["detail"]
        );
    }

    /// Issue 509: `?attachments=true` reads a page of the messages carrying attachments alone -
    /// none of a message of words.
    #[tokio::test]
    async fn a_page_of_the_messages_carrying_attachments_is_asked_for_by_the_query() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        say(&api, &cookie, session, channel, "hello there").await;

        let history = format!("/sessions/{}/channels/{}/history", session.0, channel.0);
        let carrying = page_of(&api, &cookie, &format!("{history}?attachments=true")).await;
        assert!(
            !carrying["items"].as_array().unwrap().iter().any(|item| item["said"].is_object()),
            "words alone carry nothing: {carrying}"
        );
        state.kernel.stop_session(&SecurityContext::system(), session).await.unwrap();
    }

    /// Issue 655: a channel one is not cleared for is listed as read in part once something of it
    /// was released - its history giving what was released, and nothing else of it -, and nothing
    /// is said in it.
    #[tokio::test]
    async fn a_channel_read_in_part_is_listed_as_such_and_gives_what_was_released_alone() {
        let state = state_with_alice_on_the_staff();
        let api = api(Arc::clone(&state), &[]);
        let alice_cookie = login(&api, "alice").await;
        let bob_cookie = login(&api, "bob").await;
        let alice = user_id(&api, &alice_cookie).await;
        let (session, channel) = session_of(&state, alice, &[]).await;
        state.kernel.stop_session(&SecurityContext::system(), session).await.unwrap();
        let channels = format!("/sessions/{}/channels", session.0);
        let (_, listed) = send(&api, &bob_cookie, Method::GET, &channels, None).await;
        assert_eq!(listed, json!([]), "nothing released yet: not listed");

        let states = state.kernel.state_store();
        let mut channel_state = states.get::<ChannelState>(channel).await.unwrap().unwrap();
        let context = EventContext::new(session, channel, ActorId::User(alice), "alice");
        let said = |text: &str, classification| Message {
            sender_id: ActorId::User(alice),
            content: Some(text.to_string()),
            classification,
            ..make_message(MessageId::new())
        };
        channel_state.push(&context, said("for everyone", Classification::PUBLIC));
        channel_state.push(&context, said("for the staff", Classification::CHANNEL_DEFAULT));
        states.put(channel, &mut channel_state).await.unwrap();

        let (_, listed) = send(&api, &bob_cookie, Method::GET, &channels, None).await;
        let main = &listed[0];
        assert_eq!(main["reading"], "released", "{listed}");
        assert_eq!(main["participants"], json!([]), "nothing else it holds: {main}");
        let (_, hers) = send(&api, &alice_cookie, Method::GET, &channels, None).await;
        assert_eq!(hers[0]["reading"], "whole", "{hers}");
        let channel_uri = format!("{channels}/{}", channel.0);
        let page = page_of(&api, &bob_cookie, &format!("{channel_uri}/history")).await.to_string();
        assert!(page.contains("for everyone") && !page.contains("for the staff"), "{page}");
        let said = Some(json!({ "content": "may I?" }));
        let messages = format!("{channel_uri}/messages");
        let (status, refused) = send(&api, &bob_cookie, Method::POST, &messages, said).await;
        assert_eq!(
            (status, &refused["code"]),
            (StatusCode::NOT_FOUND, &json!("channel_not_found")),
            "nothing is said in it: {refused}"
        );
    }

    /// Issue 557: a page of the channel's history is what the view of its line shows the user -
    /// with what addresses them in another thread - unless `?thread=` names a thread; each with
    /// what happens in the whole channel.
    #[tokio::test]
    async fn a_page_of_the_history_is_of_the_line_unless_a_thread_is_asked_for() {
        let state = state();
        let (api, cookie, session, channel) = stopped_session_of_alice(&state).await;
        let alice = ActorId::User(user_id(&api, &cookie).await);
        let other = ThreadId::new();
        let said = |text: &str| {
            let addressees = if text.contains("@alice") { vec![alice] } else { Vec::new() };
            Message {
                addressees,
                sender_id: alice,
                content: Some(text.to_string()),
                ..make_message(MessageId::new())
            }
        };
        let states = state.kernel.state_store();
        let mut channel_state = states.get::<ChannelState>(channel).await.unwrap().unwrap();
        let in_line = EventContext::new(session, channel, alice, "alice");
        let elsewhere = EventContext { thread_id: other, ..in_line.clone() };
        channel_state.push(&in_line, said("in the line"));
        channel_state.push(&elsewhere, said("in another thread"));
        channel_state.push(&elsewhere, said("@alice, mentioned"));
        states.put(channel, &mut channel_state).await.unwrap();

        let history = format!("/sessions/{}/channels/{}/history", session.0, channel.0);
        let line = page_of(&api, &cookie, &history).await.to_string();
        assert!(line.contains("in the line") && !line.contains("in another thread"), "{line}");
        assert!(line.contains("mentioned"), "what mentions her: {line}");
        // Issue 595: each item says the thread it happened in.
        let page = page_of(&api, &cookie, &history).await;
        let thread_of = |text: &str| {
            let items = page["items"].as_array().unwrap();
            let item = items.iter().find(|item| item.to_string().contains(text)).unwrap();
            item["thread"].clone()
        };
        assert_eq!(
            (thread_of("in the line"), thread_of("mentioned")),
            (json!(ThreadId::line(channel).to_string()), json!(other.to_string()))
        );
        let of_other = page_of(&api, &cookie, &format!("{history}?thread={}", other.0)).await;
        let of_other = of_other.to_string();
        assert!(
            of_other.contains("in another thread") && !of_other.contains("in the line"),
            "{of_other}"
        );
    }

    /// Issue 557: a page of an agent's history is of the thread `?thread=` if asked, and holds what
    /// a thread's delegate gave it to read as what it was given alone, not twice.
    #[tokio::test]
    async fn an_agents_history_is_of_a_thread_if_asked_and_holds_what_it_was_given_once() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = ActorId::User(user_id(&api, &cookie).await);
        let stores = state.kernel.entity_stores();
        let helper = stored_agent(stores, "helper", make_personality("plain"), alice).await;
        let (session, channel) =
            session_of(&state, alice.as_user_id().unwrap(), &[Participant::Agent(helper.id)]).await;
        state.kernel.stop_session(&SecurityContext::system(), session).await.unwrap();
        let in_line = |sender, event| {
            let context = EventContext::new(session, channel, sender, "someone");
            Recorded::of(&Envelope::new(context, event), sender, Audience::Everybody).unwrap()
        };
        let said = Message {
            sender_id: alice,
            content: Some("in the line".to_string()),
            ..make_message(MessageId::new())
        };
        let given = Message { content: Some("given".to_string()), ..said.clone() };
        let recipient = ActorId::Agent(helper.id);
        let delegate = ActorId::Delegate(ThreadId::new());
        let states = state.kernel.state_store();
        let mut channel_state = states.get::<ChannelState>(channel).await.unwrap().unwrap();
        channel_state.enter(in_line(alice, ActorEvent::CompleteMessageGenerated(said)));
        let given_to_read =
            ActorEvent::GivenToRead { recipient, message: given.clone(), back: None };
        channel_state.enter(in_line(delegate, given_to_read));
        channel_state.enter(in_line(recipient, ActorEvent::MessageGiven { message: given }));
        states.put(channel, &mut channel_state).await.unwrap();

        let actor = ActorPath(recipient);
        let agents =
            format!("/sessions/{}/channels/{}/actors/{actor}/history", session.0, channel.0);
        let page = page_of(&api, &cookie, &agents).await;
        let items = page["items"].as_array().unwrap();
        assert!(!items.iter().any(|item| item["given_to_read"].is_object()), "{page}");
        let given = items.iter().filter(|item| item["said"].to_string().contains("given"));
        assert_eq!(given.count(), 1, "once, as what it was given: {page}");
        assert!(page.to_string().contains("in the line"), "what was said in the line: {page}");
        let of_other =
            page_of(&api, &cookie, &format!("{agents}?thread={}", ThreadId::new().0)).await;
        assert!(!of_other.to_string().contains("in the line"), "{of_other}");
    }

    /// Issue 573: what an agent's calls used is read alone, as its state holds it; a user has
    /// none, and one who takes no part in the channel is not found. Issue 590: the participant is
    /// named by its kind and id, and a bare UUID names none.
    #[tokio::test]
    async fn what_a_participants_calls_used_is_read_alone() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = user_id(&api, &cookie).await;
        let stores = state.kernel.entity_stores();
        let helper =
            stored_agent(stores, "helper", make_personality("plain"), ActorId::User(alice)).await;
        let (session_id, channel_id) =
            session_of(&state, alice, &[Participant::Agent(helper.id)]).await;
        let used = TokenUsage {
            calls: 2,
            prompt_tokens: 3000,
            completion_tokens: 100,
            context_size: Some(8192),
            context_tokens: 1600,
        };
        let states = state.kernel.state_store();
        let mut agent_state = states
            .get::<AgentChannelState>((helper.id, channel_id))
            .await
            .unwrap()
            .unwrap_or_default();
        agent_state.threads.entry(ThreadId::line(channel_id)).or_default().used = Some(used);
        states.put((helper.id, channel_id), &mut agent_state).await.unwrap();
        let participants =
            format!("/sessions/{}/channels/{}/participants", session_id.0, channel_id.0);
        let usage_of = |actor: ActorId| format!("{participants}/{}/usage", ActorPath(actor));

        let helper = ActorId::Agent(helper.id);
        let (status, usage) = send(&api, &cookie, Method::GET, &usage_of(helper), None).await;
        assert_eq!((status, usage), (StatusCode::OK, serde_json::to_value(used).unwrap()));
        let (status, usage) =
            send(&api, &cookie, Method::GET, &usage_of(ActorId::User(alice)), None).await;
        assert_eq!((status, usage), (StatusCode::OK, Value::Null), "a user's calls are none");
        let stranger = ActorId::Agent(AgentId::new());
        let (status, missing) = send(&api, &cookie, Method::GET, &usage_of(stranger), None).await;
        assert_eq!(
            (status, missing["code"].clone()),
            (StatusCode::NOT_FOUND, json!("actor_not_found"))
        );
        let bare = format!("{participants}/{}/usage", Uuid::new_v4());
        let (status, refused) = send(&api, &cookie, Method::GET, &bare, None).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::BAD_REQUEST, json!("invalid_path")),
            "a bare UUID names no actor"
        );
        state.kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// Issue 602: a participant of the channel is taken into a further thread of it and let go
    /// from it alone; taken in twice, or let go from the last thread it takes part in, it is told
    /// why. Issue 595: the channel lists the thread and where its participants take part, and the
    /// thread is stopped alone.
    #[tokio::test]
    async fn a_thread_takes_participants_in_lets_them_go_and_is_stopped_alone() {
        use caelumora_domain::channel::ThreadOrigin;
        use caelumora_kernel::channel::ThreadSpec;
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice_id = user_id(&api, &cookie).await;
        let alice = ActorId::User(alice_id);
        let (session_id, channel_id) = session_of(&state, alice_id, &[]).await;
        let system = SecurityContext::system();
        let session = state.kernel.open_session(&system, session_id).await.unwrap();
        let line = ThreadId::line(channel_id);
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let thread =
            session.open_thread(&system, channel_id, ThreadSpec::new(origin)).await.unwrap();
        let threads = format!("/sessions/{}/channels/{}/threads", session_id.0, channel_id.0);
        let participants = |thread: ThreadId| format!("{threads}/{}/participants", thread.0);
        let taking_in = Some(json!({ "participant": alice }));

        let (status, _) =
            send(&api, &cookie, Method::POST, &participants(thread), taking_in.clone()).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "taken in");
        let (status, refused) =
            send(&api, &cookie, Method::POST, &participants(thread), taking_in).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::CONFLICT, json!("already_in_thread"))
        );
        let leave = |thread| format!("{}/{}/leave", participants(thread), ActorPath(alice));
        let (status, _) = send(&api, &cookie, Method::POST, &leave(thread), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "out of the thread by her own act");
        let (status, refused) = send(&api, &cookie, Method::POST, &leave(line), None).await;
        assert_eq!((status, refused["code"].clone()), (StatusCode::CONFLICT, json!("last_thread")));
        let hers = |thread| format!("{}/{}", participants(thread), ActorPath(alice));
        let join = format!("{}/join", hers(thread));
        let (status, _) = send(&api, &cookie, Method::POST, &join, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "into the thread again by her own act");
        // Issue 595: the channel lists its open threads, and where its participants take part.
        let channel_uri = format!("/sessions/{}/channels/{}", session_id.0, channel_id.0);
        let (status, channel) = send(&api, &cookie, Method::GET, &channel_uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (&channel["threads"][0]["id"], &channel["threads"][0]["opening"]["origin"]["thread"]),
            (&json!(thread.to_string()), &json!(line.to_string())),
            "the thread open, where it hangs: {channel}"
        );
        let mut taking_part: Vec<String> =
            serde_json::from_value(channel["participants"][0]["threads"].clone()).unwrap();
        taking_part.sort();
        let mut both = vec![line.to_string(), thread.to_string()];
        both.sort();
        assert_eq!(taking_part, both, "she takes part in the line and the thread");
        let (status, _) = send(&api, &cookie, Method::DELETE, &hers(thread), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "let go by the channel's owner");
        // Issue 595: a thread is stopped alone, one not open is not found.
        let cancel = |thread: ThreadId| format!("{threads}/{}/cancel", thread.0);
        let (status, _) = send(&api, &cookie, Method::POST, &cancel(thread), None).await;
        assert_eq!(status, StatusCode::OK, "the thread stopped");
        let (status, refused) =
            send(&api, &cookie, Method::POST, &cancel(ThreadId::new()), None).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::NOT_FOUND, json!("thread_not_found"))
        );

        state.kernel.stop_session(&system, session_id).await.unwrap();
    }

    /// Issue 602: a message is said in the thread the request names, and a command issued there -
    /// a nudge of someone who takes part there, refused for one who does not.
    #[tokio::test]
    async fn a_message_and_a_command_happen_in_the_thread_they_name() {
        use caelumora_domain::channel::ThreadOrigin;
        use caelumora_kernel::channel::ThreadSpec;
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let bobs = login(&api, "bob").await;
        let alice = user_id(&api, &cookie).await;
        let bob = user_id(&api, &bobs).await;
        let (session_id, channel_id) = session_of(&state, alice, &[Participant::User(bob)]).await;
        let system = SecurityContext::system();
        let session = state.kernel.open_session(&system, session_id).await.unwrap();
        let origin = ThreadOrigin { thread: ThreadId::line(channel_id), message: MessageId::new() };
        let thread =
            session.open_thread(&system, channel_id, ThreadSpec::new(origin)).await.unwrap();
        let channel_uri = format!("/sessions/{}/channels/{}", session_id.0, channel_id.0);

        let said = Some(json!({ "content": "aside", "thread": thread }));
        let (status, _) =
            send(&api, &cookie, Method::POST, &format!("{channel_uri}/messages"), said).await;
        assert_eq!(status, StatusCode::OK, "said in the thread named");
        let of_thread = format!("{channel_uri}/history?thread={}", thread.0);
        time::timeout(Duration::from_secs(5), async {
            while !page_of(&api, &cookie, &of_thread).await.to_string().contains("aside") {
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("in the thread's history");
        let of_line = page_of(&api, &cookie, &format!("{channel_uri}/history")).await;
        assert!(!of_line.to_string().contains("aside"), "not in the line's: {of_line}");

        let commands = format!("{channel_uri}/commands");
        let nudge =
            |thread: Option<ThreadId>| Some(json!({ "line": "nudge bob", "thread": thread }));
        let (status, _) = send(&api, &cookie, Method::POST, &commands, nudge(None)).await;
        assert_eq!(status, StatusCode::OK, "bob takes part in the line");
        let (status, refused) =
            send(&api, &cookie, Method::POST, &commands, nudge(Some(thread))).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::BAD_REQUEST, json!("invalid_command_arguments")),
            "bob takes no part in the thread"
        );
        state.kernel.stop_session(&system, session_id).await.unwrap();
    }

    /// Issue 690: a message fails at once where its writer may say nothing in the thread it names -
    /// one closed or not the channel's is not found, one whose circle is closed to them a conflict.
    #[tokio::test]
    async fn a_message_where_its_writer_may_say_nothing_fails_at_once() {
        use caelumora_domain::channel::Circle;
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = user_id(&api, &cookie).await;
        let (session_id, channel_id) = session_of(&state, alice, &[]).await;
        let system = SecurityContext::system();
        let session = state.kernel.open_session(&system, session_id).await.unwrap();
        let origin = ThreadOrigin { thread: ThreadId::line(channel_id), message: MessageId::new() };
        let closed = session.open_thread(&system, channel_id, ThreadSpec::new(origin)).await;
        let closed = closed.unwrap();
        let channel = session.channel(channel_id).expect("its channel");
        assert!(channel.close_thread_by_procedure(&system, closed).await.unwrap(), "closed");
        let circle = ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(origin) };
        let circle = session.open_thread(&system, channel_id, circle).await.unwrap();
        let messages = format!("/sessions/{}/channels/{}/messages", session_id.0, channel_id.0);

        let said_in = |thread: ThreadId| Some(json!({ "content": "here", "thread": thread }));
        for (thread, refused_with) in [
            (closed, (StatusCode::NOT_FOUND, json!("thread_not_found"))),
            (ThreadId::new(), (StatusCode::NOT_FOUND, json!("thread_not_found"))),
            (circle, (StatusCode::CONFLICT, json!("closed_circle"))),
        ] {
            let (status, refused) =
                send(&api, &cookie, Method::POST, &messages, said_in(thread)).await;
            assert_eq!((status, refused["code"].clone()), refused_with);
        }
        state.kernel.stop_session(&system, session_id).await.unwrap();
    }

    /// Issue 690: a command issued in a thread closed, or one the channel does not have, is not
    /// found, as a message there is.
    #[tokio::test]
    async fn a_command_in_a_thread_not_open_is_not_found() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = user_id(&api, &cookie).await;
        let (session_id, channel_id) = session_of(&state, alice, &[]).await;
        let system = SecurityContext::system();
        let session = state.kernel.open_session(&system, session_id).await.unwrap();
        let origin = ThreadOrigin { thread: ThreadId::line(channel_id), message: MessageId::new() };
        let closed = session.open_thread(&system, channel_id, ThreadSpec::new(origin)).await;
        let closed = closed.unwrap();
        let channel = session.channel(channel_id).expect("its channel");
        assert!(channel.close_thread_by_procedure(&system, closed).await.unwrap(), "closed");
        let commands = format!("/sessions/{}/channels/{}/commands", session_id.0, channel_id.0);

        for thread in [closed, ThreadId::new()] {
            let help = Some(json!({ "line": "help", "thread": thread }));
            let (status, refused) = send(&api, &cookie, Method::POST, &commands, help).await;
            assert_eq!(
                (status, refused["code"].clone()),
                (StatusCode::NOT_FOUND, json!("thread_not_found"))
            );
        }
        state.kernel.stop_session(&system, session_id).await.unwrap();
    }

    /// Issue 595: a user opens a thread at a message of the line, with an agent of theirs new to
    /// the channel, which takes part in the thread alone; at a message not said there, it is not
    /// found.
    #[tokio::test]
    async fn a_user_opens_a_thread_at_a_message_of_the_line_with_an_agent_of_theirs() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = ActorId::User(user_id(&api, &cookie).await);
        let stores = state.kernel.entity_stores();
        let helper = stored_agent(stores, "helper", make_personality("plain"), alice).await;
        let (session_id, channel_id) = session_of(&state, alice.as_user_id().unwrap(), &[]).await;
        let channel_uri = format!("/sessions/{}/channels/{}", session_id.0, channel_id.0);
        let message = say(&api, &cookie, session_id, channel_id, "look at this").await;

        let threads = format!("{channel_uri}/threads");
        let opening = Some(json!({ "message": message, "founders": [ActorId::Agent(helper.id)] }));
        let (status, opened) = send(&api, &cookie, Method::POST, &threads, opening).await;
        assert_eq!(status, StatusCode::CREATED, "{opened}");
        assert_eq!(
            (&opened["opening"]["origin"]["message"], &opened["opening"]["circle"]),
            (&message, &json!("open"))
        );
        let (_, channel) = send(&api, &cookie, Method::GET, &channel_uri, None).await;
        assert_eq!(channel["threads"][0], opened, "answered as the channel lists it");
        let participants = channel["participants"].as_array().unwrap();
        let of = |id: ActorId| {
            let id = serde_json::to_value(id).unwrap();
            participants.iter().find(|m| m["id"] == id).map(|m| m["threads"].clone())
        };
        assert_eq!(of(ActorId::Agent(helper.id)), Some(json!([opened["id"]])), "the thread alone");
        assert!(of(alice)
            .is_some_and(|threads| threads.to_string().contains(&opened["id"].to_string())));

        let nowhere = Some(json!({ "message": MessageId::new() }));
        let (status, refused) = send(&api, &cookie, Method::POST, &threads, nowhere).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::NOT_FOUND, json!("message_not_found"))
        );
        state.kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// Issue 659: a thread is opened in a session that does not run without starting it, answered
    /// with the thread as the channel lists it, which it does stopped as well.
    #[tokio::test]
    async fn a_thread_is_opened_in_a_session_that_does_not_run() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = ActorId::User(user_id(&api, &cookie).await);
        let stores = state.kernel.entity_stores();
        let helper = stored_agent(stores, "helper", make_personality("plain"), alice).await;
        let (session_id, channel_id) = session_of(&state, alice.as_user_id().unwrap(), &[]).await;
        let channel_uri = format!("/sessions/{}/channels/{}", session_id.0, channel_id.0);
        let message = say(&api, &cookie, session_id, channel_id, "look at this").await;
        let system = SecurityContext::system();
        assert!(state.kernel.stop_session(&system, session_id).await.unwrap(), "it ran");

        let threads = format!("{channel_uri}/threads");
        let opening = Some(json!({ "message": message, "founders": [ActorId::Agent(helper.id)] }));
        let (status, opened) = send(&api, &cookie, Method::POST, &threads, opening).await;
        assert_eq!(status, StatusCode::CREATED, "{opened}");
        let (_, channel) = send(&api, &cookie, Method::GET, &channel_uri, None).await;
        assert_eq!(channel["threads"][0], opened, "answered as the channel lists it");
        let stopped = !state.kernel.stop_session(&system, session_id).await.unwrap();
        assert!(stopped, "not started to open it");
    }

    /// Issues 594, 648: how many inquiries wait for a user in a channel - here questions put to
    /// them - is given where one is asked for alone and where the channels are listed, also with
    /// their session; the user answers them by their id, with what they reply, and they wait no
    /// more. An answer that cannot be given is refused as such; one to an approval goes to the
    /// approver, which holds it.
    #[tokio::test]
    async fn a_user_is_given_what_waits_for_them_and_answers_it() {
        use caelumora_domain::inquiry::testing::make_asked_questions;
        use caelumora_domain::inquiry::Inquiry;
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let alice = user_id(&api, &cookie).await;
        let (session_id, channel_id) = session_of(&state, alice, &[]).await;
        let system = SecurityContext::system();
        let session = state.kernel.open_session(&system, session_id).await.unwrap();
        let channel = session.channel(channel_id).expect("the channel runs");
        let actor = channel.user_actor(alice).expect("her actor runs");
        let alice_id = ActorId::User(alice);
        let asked = make_asked_questions(session_id, channel_id, AgentId::new(), alice_id);
        let id = asked.id;
        let sender = ActorId::Agent(asked.agent_id);
        let context = EventContext { sender_id: sender, ..channel.event_context() };
        let event = ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), to: None };
        actor.take_in_as_routed(Envelope::new(context, event)).await;

        let channels = format!("/sessions/{}/channels", session_id.0);
        let channel_uri = format!("{channels}/{}", channel_id.0);
        let (_, alone) = send(&api, &cookie, Method::GET, &channel_uri, None).await;
        assert_eq!(alone["waiting"], 1, "asked for alone");
        let (_, listed) = send(&api, &cookie, Method::GET, &channels, None).await;
        assert_eq!(listed[0]["waiting"], 1, "listed");
        let session_uri = format!("/sessions/{}", session_id.0);
        let (_, with_session) = send(&api, &cookie, Method::GET, &session_uri, None).await;
        assert_eq!(with_session["channels"][0]["waiting"], 1, "listed with its session");

        let answering = format!("{channel_uri}/inquiries/{}", id.0);
        let reply = |reply| send(&api, &cookie, Method::POST, &answering, Some(reply));
        let (status, body) = reply(json!({ "responses": [] })).await;
        assert_eq!((status, &body["code"]), (StatusCode::BAD_REQUEST, &json!("invalid_answer")));
        let text = json!({ "responses": [{ "kind": "text", "text": "Kaya" }] });
        assert_eq!(reply(text.clone()).await.0, StatusCode::OK, "answered");
        let (_, alone) = send(&api, &cookie, Method::GET, &channel_uri, None).await;
        assert_eq!(alone["waiting"], 0, "waiting no more");
        let (status, body) = reply(text).await;
        assert_eq!((status, &body["code"]), (StatusCode::NOT_FOUND, &json!("question_not_found")));
        let again = make_asked_questions(session_id, channel_id, AgentId::new(), alice_id);
        let context = EventContext { sender_id: sender, ..channel.event_context() };
        let event = ActorEvent::InquiryPut { inquiry: Inquiry::Questions(again.clone()), to: None };
        actor.take_in_as_routed(Envelope::new(context, event)).await;
        let declining = format!("{channel_uri}/inquiries/{}", again.id.0);
        let (status, _) =
            send(&api, &cookie, Method::POST, &declining, Some(json!("declined"))).await;
        assert_eq!(status, StatusCode::OK, "declined");
        let approval = format!("{channel_uri}/inquiries/{}", InquiryId::new().0);
        let approved = json!({ "approval": { "approved": true } });
        let (status, _) = send(&api, &cookie, Method::POST, &approval, Some(approved)).await;
        assert_eq!(status, StatusCode::OK, "on its way to the approver, which refuses it");
        state.kernel.stop_session(&system, session_id).await.unwrap();
    }

    /// Issue 595: what others say in a thread is new to a user there, given with the thread as
    /// the channel lists it and not counted in the channel; marking the thread read at a message of
    /// its own clears it, at one of the line it is not found.
    #[tokio::test]
    async fn a_thread_is_read_apart_from_its_channel() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let alice_cookie = login(&api, "alice").await;
        let bob_cookie = login(&api, "bob").await;
        let alice = user_id(&api, &alice_cookie).await;
        let bob = Participant::User(user_id(&api, &bob_cookie).await);
        let (session_id, channel_id) = session_of(&state, alice, &[bob]).await;
        let channel_uri = format!("/sessions/{}/channels/{}", session_id.0, channel_id.0);
        let message = say(&api, &alice_cookie, session_id, channel_id, "look at this").await;
        let threads = format!("{channel_uri}/threads");
        let opening = Some(json!({ "message": message }));
        let (status, opened) = send(&api, &alice_cookie, Method::POST, &threads, opening).await;
        assert_eq!(status, StatusCode::CREATED, "{opened}");
        let thread = &opened["id"];
        let his = say_in(&api, &bob_cookie, session_id, channel_id, Some(thread), "aside").await;

        let unread = || async {
            let (_, channel) = send(&api, &alice_cookie, Method::GET, &channel_uri, None).await;
            (channel["unread"]["messages"].clone(), channel["threads"][0]["unread"].clone())
        };
        let new_in_thread = json!({ "messages": 1, "addressed": false });
        assert_eq!(unread().await, (json!(0), new_in_thread), "his aside, in the thread alone");
        let read = format!("{threads}/{}/read", thread.as_str().unwrap());
        let (status, _) =
            send(&api, &alice_cookie, Method::PUT, &read, Some(json!({ "message_id": his }))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let read_up_to_his = json!({ "messages": 0, "addressed": false, "read_up_to": his });
        assert_eq!(unread().await, (json!(0), read_up_to_his));
        let of_the_line = Some(json!({ "message_id": message }));
        let (status, refused) = send(&api, &alice_cookie, Method::PUT, &read, of_the_line).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::NOT_FOUND, json!("message_not_found")),
            "a message of the line is not the thread's"
        );
        state.kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// Who takes no part in a channel cannot follow it, whether it runs or
    /// not.
    #[tokio::test]
    async fn only_a_participant_follows_a_channel() {
        let state = state();
        let (api, _, session, channel) = stopped_session_of_alice(&state).await;
        let bob = login(&api, "bob").await;
        let uri = format!("/sessions/{}/channels/{}/events", session.0, channel.0);
        for _ in [false, true] {
            let (status, _) = send(&api, &bob, Method::GET, &uri, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            state.kernel.open_session(&SecurityContext::system(), session).await.unwrap();
        }
    }

    #[test]
    fn a_context_that_cannot_be_shown_says_why() {
        let actor = ActorId::None;
        let message = MessageId::new();
        let attributes = SecurityAttributes::systems();
        let refused = ActionType::custom(Agent::KIND, &READ_CONTEXT, &attributes).refused();
        assert_eq!(
            ApiError::from(ViewError::Forbidden { actor, refused }).code(),
            "agent_forbidden"
        );
        assert_eq!(ApiError::from(ViewError::NoContext { actor }).code(), "context_not_recorded");
        assert_eq!(
            ApiError::from(AgentContextError::NotRecorded { actor, message }).code(),
            "context_not_recorded"
        );
        assert_eq!(
            ApiError::from(AgentContextError::Unavailable { actor, message }).code(),
            "context_unavailable"
        );
        assert_eq!(
            ApiError::from(ViewError::Failed(anyhow::anyhow!("disk"))).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
