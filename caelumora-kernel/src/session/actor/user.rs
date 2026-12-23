//! `UserActor`: a user's actor in a channel, through which what they say, run and answer goes,
//! and through whose outbox a frontend follows the channel for them (`ChannelWatch`, issue 386).

mod open_inquiries;

use crate::kernel::ParticipantRuntime;
use crate::session::actor::{ChannelAnswering, Shown};
use crate::session::channel::{ChannelController, ChannelError, ChannelLoop};
use crate::session::command::{first_word, names, CommandReply, SessionOperations};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Answering};
use caelumora_api::command::{read_arguments, CommandError};
use caelumora_api::session_operations::{
    InvokedIn, SessionOperationsReader, SessionOperationsWriter,
};
use caelumora_api::transport::{EventReceiver, EventSender, TransportError};
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, Envelope, RetryTarget, SpanId,
};
use caelumora_domain::approval::{
    Approval, ApprovalDecision, ApprovalRule, ApprovalRuleId, RuleDecision,
};
use caelumora_domain::channel::{ChannelId, ThreadId};
use caelumora_domain::command::{addressed, CommandVisibility};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::ContentId;
use caelumora_domain::history::Takes;
use caelumora_domain::inquiry::{Answer, Asked, Inquiry, InquiryId, InquiryReply};
use caelumora_domain::mention::{handle_of, is_group_handle};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::{Invoker, OperationDescription};
use caelumora_domain::session::SessionId;
use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
use caelumora_domain::value::name::{named, Name};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::work::TurnId;
use caelumora_security::{ActionType, SecurityContext, Verb};
use caelumora_users::UserController;
use chrono::{DateTime, Utc};
use open_inquiries::OpenInquiries;
use std::future;
use std::sync;
use std::sync::{Arc, PoisonError};
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
#[cfg(any(test, feature = "test-support"))]
use tokio::sync::broadcast::error::TryRecvError;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::{broadcast, mpsc, oneshot, Mutex, MutexGuard};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

#[derive(Debug)]
pub struct UserActor {
    id: ActorId,
    session_id: SessionId,
    channel_id: ChannelId,
    user: Arc<UserController>,
    participant_runtime: ParticipantRuntime,
    channel: Arc<ChannelController>,
    // Envelopes built by `send_message` / `answer`, forwarded into the
    // channel by `run`.
    user_rx: Mutex<Receiver<Outgoing>>,
    user_tx: Sender<Outgoing>,
    /// Where what the actor shows its user goes, to everyone who follows it (issues 220, 386): what
    /// it is routed and says, between the start and the end of each run. Its user's outbox in the
    /// channel, which outlives this actor (`OutboxManager`).
    outbox: broadcast::Sender<Shown>,
    // Cancelled when the actor is to end - it left the channel, or the
    // channel stopped: what ends `run`.
    ended: CancellationToken,
    /// Where its run stands, so that its start and end are shown once each
    /// (issue 386).
    run: sync::Mutex<Run>,
    /// The inquiries shown to this user that are open (issues 165, 594, 648): what waits for them,
    /// what they may answer and in which thread, and what a message of theirs names as declined
    /// (issue 690).
    open_inquiries: OpenInquiries,
}

/// The channel as a user follows it (issues 104, 220, 386): what their
/// actor in it shows - what it is routed and says for them, and where its
/// runs begin and end -, across its runs: also while the channel does not
/// run, so that whoever follows it sees it run again. Only a participant
/// follows a channel live, and only through their actor's outbox. Any number
/// may follow - two tabs, two devices (issue 220); without anyone following,
/// what is shown is dropped.
pub struct ChannelWatch {
    shown: broadcast::Receiver<Shown>,
    /// Keeps the outbox while no actor runs, so that it never closes: held, never read.
    _outbox: broadcast::Sender<Shown>,
}

impl ChannelWatch {
    /// Follows `outbox` from now on.
    pub(crate) fn of(outbox: &broadcast::Sender<Shown>) -> Self {
        Self { shown: outbox.subscribe(), _outbox: outbox.clone() }
    }

    /// What is shown next. One that falls `OUTBOX_CAPACITY` items behind
    /// loses the oldest (`Lagged`) rather than stalling the actor, which
    /// would also stop it from forwarding what the user sends.
    ///
    /// # Errors
    /// `Lagged` with how many were lost.
    pub async fn next(&mut self) -> Result<Shown, Lagged> {
        match self.shown.recv().await {
            Ok(shown) => Ok(shown),
            Err(RecvError::Lagged(lost)) => Err(Lagged(lost)),
            // Held by this watch, the outbox is never closed.
            Err(RecvError::Closed) => future::pending().await,
        }
    }
}

/// What the tests read of a watch past its own API: the envelopes alone, past where runs begin
/// and end, which whoever follows a channel takes in (`next`).
#[cfg(any(test, feature = "test-support"))]
impl ChannelWatch {
    /// The next envelope shown, past where runs begin and end: for tests alone, since whoever
    /// follows a channel takes in where its runs begin and end (`next`).
    ///
    /// # Errors
    /// As `next`.
    pub async fn recv(&mut self) -> Result<Envelope, Lagged> {
        loop {
            if let Shown::Envelope(envelope) = self.next().await? {
                return Ok(envelope);
            }
        }
    }

    /// The next envelope shown, if one was, past where runs begin and end; `None` if none was: for
    /// tests alone, as `recv`.
    ///
    /// # Errors
    /// As `next`.
    pub fn try_recv(&mut self) -> Result<Option<Envelope>, Lagged> {
        loop {
            match self.shown.try_recv() {
                Ok(Shown::Envelope(envelope)) => return Ok(Some(envelope)),
                Ok(Shown::Started | Shown::Ended) => {}
                Err(TryRecvError::Lagged(lost)) => return Err(Lagged(lost)),
                // Held by this watch, the outbox is never closed.
                Err(TryRecvError::Empty | TryRecvError::Closed) => return Ok(None),
            }
        }
    }
}

/// What a `ChannelWatch` that fell behind lost of what was shown: how many
/// (issue 561) - the one way following a channel fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} of what was shown were lost")]
pub struct Lagged(pub u64);

impl UserActor {
    /// The actor of the user `user` - the session's controller of them,
    /// shared with their actors in its other channels (issue 120) - in the
    /// channel of `participant_runtime`.
    pub async fn new(
        user: Arc<UserController>,
        participant_runtime: ParticipantRuntime,
    ) -> Result<Self> {
        let channel_controller = Arc::clone(participant_runtime.channel_controller());
        let channel = channel_controller.load();
        let user_id = user.id();

        let (utx, urx) = mpsc::channel(100);
        let outbox =
            participant_runtime.outbox_manager().outbox(channel.id, ActorId::User(user_id));

        Ok(Self {
            id: ActorId::User(user_id),
            session_id: channel.session_id,
            channel_id: channel.id,
            user,
            participant_runtime,
            channel: channel_controller,
            user_rx: Mutex::new(urx),
            user_tx: utx,
            outbox,
            ended: CancellationToken::new(),
            run: sync::Mutex::new(Run::Before),
            open_inquiries: OpenInquiries::new(ActorId::User(user_id)),
        })
    }

    /// An envelope from this user, in the span `span_id`, in `thread` (issue 602). Envelopes are
    /// only ever built here, so the sender, session and channel are always this actor's own
    /// (`Answering::own`), whatever the caller of `send_message` is. Nothing of what a user says is
    /// for its owner alone: it is sent as it is (`Answering::envelope`).
    fn envelope(&self, event: ActorEvent, span_id: SpanId, thread: ThreadId) -> Envelope {
        Answering::own(self.session_id, self.channel_id, thread, self.id(), self.name())
            .with_span(span_id)
            .envelope(event)
    }

    /// The thread `thread` names, the channel's line if `None` (issue 602): where what this user
    /// says, asks or issues happens.
    fn in_thread(&self, thread: Option<ThreadId>) -> ThreadId {
        thread.unwrap_or(ThreadId::line(self.channel_id))
    }

    /// An envelope from this user in the channel's line, in the span `span_id`: what happens in
    /// the whole channel - a change of a message (issue 602).
    fn in_line(&self, event: ActorEvent, span_id: SpanId) -> Envelope {
        self.envelope(event, span_id, ThreadId::line(self.channel_id))
    }

    /// The open inquiries put to this user that they have not answered, the oldest first: what
    /// waits for them in the channel (issue 594), what they may answer, and - questions - what a
    /// message of theirs in their thread names as declined (issue 690).
    pub fn inquiries_to_answer(&self) -> Vec<Inquiry> {
        self.open_inquiries.to_answer()
    }

    /// Announces that what waits for this user changed (issue 594), where it differs from
    /// `announced`, what was announced last in the run, which it becomes: once the actor took in or
    /// sent what changed it - an inquiry put or ended, an answer of the user's, a message of theirs
    /// declining questions. A count: one inquiry ended and another put within one pass leave it
    /// as it was, and announce nothing (`CHANNELS.md`, *What waits for a user*).
    fn announce_waiting(&self, announced: &mut usize) {
        let waiting = self.open_inquiries.waiting();
        if *announced != waiting {
            *announced = waiting;
            self.channel.announce_waiting_changed(self.id());
        }
    }

    /// Answers the inquiry `id` with `reply` (issues 165, 567), in the thread it was put in (issue
    /// 602) - the line for an approval this actor does not keep -, and returns the `span_id`, as
    /// `send_message` does. Once sent, the inquiry is this user's to answer no more (issue 580),
    /// also where the channel rejects the answer (`EventRejected`, issue 304): the reason is a
    /// standing one, and answering again would only be rejected again.
    ///
    /// To an approval the user says whether they approve, with their part alone - their own, never
    /// one of their rules (`ApprovalDecision::by_rule`, issue 419): which agent asked, and whether
    /// they may approve its calls, the approver tells, which holds the approval and counts an
    /// answer whatever thread it comes in; one it does not count it refuses (`EventRefused`). An
    /// answer to questions is looked at here, so that the user learns at once if it cannot be
    /// given: whether they are open and put to the user, and whether the responses answer them as
    /// asked. Whether the user may answer in the channel at all (`AnswerChannel`) is the channel's
    /// to decide as it admits the answer; the agent asking checks again what it takes. A reply of
    /// the other kind is not one to what the inquiry asks: an approval reply goes to the approver
    /// however this actor knows the id, which refuses it as it holds no such approval; responses
    /// or a decline to an approval are refused here, as to questions not open.
    ///
    /// # Errors
    /// `ChannelError::Question` with why questions cannot be answered so; an error if the channel
    /// is gone.
    pub async fn answer(&self, id: InquiryId, reply: InquiryReply) -> Result<SpanId> {
        self.channel_loop()?;
        let refused =
            |reason| ChannelError::Question { question: id, channel: self.channel_id, reason };
        let (answer, thread) = match reply {
            InquiryReply::Approval { approved } => {
                let decision = self.decision(None);
                (Answer::Approval { approved, decision }, self.open_inquiries.answered_approval(id))
            }
            InquiryReply::Responses(responses) => {
                let answered = self.open_inquiries.answered_questions(id, Some(&responses));
                let (agent_id, thread) = answered.map_err(refused)?;
                (Answer::Responses { agent_id, responses }, Some(thread))
            }
            InquiryReply::Declined => {
                let answered = self.open_inquiries.answered_questions(id, None);
                let (agent_id, thread) = answered.map_err(refused)?;
                (Answer::Declined { agent_id }, Some(thread))
            }
        };
        let span_id = SpanId::new();
        let event = ActorEvent::InquiryAnswered { id, answer };
        self.send(self.envelope(event, span_id, self.in_thread(thread))).await?;
        Ok(span_id)
    }

    /// Sends a message from this user into the channel, in `thread` - its line if `None` (issue
    /// 602) -: its text `content` and the attachments `attachments` names, which the user uploaded
    /// for the channel (`AttachmentManager::create`, issue 282), classified `classification` - the
    /// channel's if `None` (issue 133). A user may release what they write: classify it for a wider
    /// audience or a lower level than the channel, as long as it may flow into the channel. Whether
    /// it may is the channel's to decide as it admits the message, which tells the user of a
    /// rejection (`EventRejected`, issue 304) - the user asks nothing of the policy for what they
    /// send. Whether the user may say anything in the thread is asked ahead
    /// (`ChannelLoop::require_may_say`, issue 690), so that they are told at once and nobody is
    /// woken, as the channel asks again as it comes. It names the questions it declines, said
    /// instead of answering them (`declined_by_saying`, `Message::declines`), which the agent that
    /// asked declines as it hears it (`ToolStep::spoken`, issues 165, 690) - only what the channel
    /// admitted.
    ///
    /// Returns the `span_id` of the envelopes it starts, which every envelope
    /// caused by the message carries as well (see `caelumora_api::logging`).
    ///
    /// # Errors
    /// `ChannelError::ThreadNotOpen` or `ClosedCircle` where the user may say nothing in the
    /// thread; `AttachmentError::NotFound` for an attachment that is not one of this user's
    /// uploads for the channel; an error if the channel is gone.
    pub async fn send_message(
        &self,
        thread: Option<ThreadId>,
        content: Option<String>,
        classification: Option<Classification>,
        attachments: Vec<ContentId>,
    ) -> Result<SpanId> {
        let channel_loop = self.channel_loop()?;
        let thread = self.in_thread(thread);
        channel_loop.require_may_say(self.id(), thread)?;
        let classification = classification.unwrap_or_else(|| channel_loop.classification());
        let attachments = self.participant_runtime.attachment_manager().named(
            self.id,
            self.channel_id,
            &attachments,
            &[],
        )?;
        let mut msg = Message {
            role: MessageRole::User,
            content,
            attachments,
            id: MessageId::new(),
            sender_id: self.id(),
            sender_name: self.name().to_string(),
            declines: self.declined_by_saying(&channel_loop, thread).await,
            ..Message::new(classification)
        };
        // Resolved as the channel will, for the actor shows its own message before (issue 220).
        msg.resolve_mentions(&channel_loop.mentions(), &channel_loop.taking_part_in(thread));
        // Both stem from one user action: one span. The request to wake the channel's agents for
        // it comes first - the channel does not wake by itself (issue 90). Said outside of any
        // turn, the message is answered by itself (issue 258).
        let span_id = SpanId::new();
        self.send(self.envelope(ActorEvent::WakeupRequested, span_id, thread)).await?;
        let said = ActorEvent::CompleteMessageGenerated(msg);
        self.send(self.envelope(said, span_id, thread)).await?;
        Ok(span_id)
    }

    /// The questions a message of this user's said in `thread` declines (`Message::declines`,
    /// issue 690): those shown to them and open there (`OpenInquiries::shown_in`), where they may
    /// answer questions in the channel at all (`ChannelLoop::may_answer_questions`) - asked ahead,
    /// as the channel asks again as the message comes; none otherwise.
    async fn declined_by_saying(
        &self,
        channel_loop: &ChannelLoop,
        thread: ThreadId,
    ) -> Vec<InquiryId> {
        let shown = self.open_inquiries.shown_in(thread);
        if shown.is_empty() || !channel_loop.may_answer_questions(&self.security_context()).await {
            return Vec::new();
        }
        shown
    }

    /// Sends `call`, a call this user made themselves - a command they ran in the workspace (issue
    /// 587), a sub-agent they started (issue 690) -, as their message `message`, as the command
    /// they made it with begins - its id made as it was issued (`CommandContext::record_call`) -,
    /// marked as theirs (`Invoker::Person`, issue 645), in `thread` (issue 602), classified as the
    /// channel; its result follows as a message of its own, as a model's turn sends its results
    /// (`CallUnderWay`). The others hear the call and its result as the call is stamped heard, as
    /// what the user did, and it asks nobody to respond, saying nothing in words
    /// (`Message::says_something`); nor does it wake anyone. Whether the result may enter the
    /// channel is the channel's to decide as it admits it. The kernel's alone: what a frontend
    /// hands over as a result would be its word for what came out.
    ///
    /// # Errors
    /// An error if the channel is gone.
    pub(crate) async fn send_call(
        &self,
        message: MessageId,
        thread: ThreadId,
        call: ToolCall,
    ) -> Result<CallUnderWay> {
        let channel_loop = self.channel_loop()?;
        let classification = channel_loop.classification();
        let call = ToolCall { invoker: Invoker::Person(self.user.id()), ..call };
        let msg = Message {
            role: MessageRole::User,
            content: None,
            tool_calls: vec![call.clone()],
            id: message,
            sender_id: self.id(),
            sender_name: self.name().to_string(),
            ..Message::new(classification.clone())
        };
        let answering =
            Answering::own(self.session_id, self.channel_id, thread, self.id(), self.name())
                .with_span(SpanId::new());
        let said = ActorEvent::CompleteMessageGenerated(msg);
        let forwarding = self.queue_forwarded(answering.envelope(said)).await?;
        // Under way once queued, so that a command dropped while it waits answers it as
        // interrupted; a call never queued is answered by nothing.
        let mut under_way = CallUnderWay {
            user_tx: self.user_tx.clone(),
            answering,
            call,
            started_at: Utc::now(),
            classification,
            answered: false,
        };
        if let Err(e) = self.until_forwarded(forwarding).await {
            // Never forwarded, so never recorded: nothing to answer.
            under_way.answered = true;
            return Err(e);
        }
        Ok(under_way)
    }

    /// Modifies this user's message `message` to read `content` from now on (issue 234), with the
    /// attachments `attachments` names - those it carries that it keeps, and uploads of the user
    /// for the channel to add (issue 282) -, classified `classification` - as it is classified now
    /// if `None`. The modified message speaks as its author, as every message does, and only its
    /// author's actor can send it (issue 228): another's is refused here, without asking the
    /// policy, as its transport would not pass it on. Whether they may modify it (`UpdateMessage`),
    /// whether it can be changed - not taken back - and whether it may enter the channel so
    /// classified is the channel's to decide as it admits the modification, as for `send_message`
    /// (issue 567). The message keeps its place; nobody is asked to respond to it.
    ///
    /// Returns the `span_id` of the envelope, as `send_message` does.
    ///
    /// # Errors
    /// `ChannelError::MessageNotFound` if the channel has no such message, `Forbidden` if it is not
    /// this user's; `AttachmentError::NotFound` for an attachment that is neither the message's as
    /// it stands nor an upload of the user's for the channel - of a message taken back, which
    /// carries none any more, every one it carried (issue 567); an error if the channel is gone.
    pub async fn modify_message(
        &self,
        message: MessageId,
        content: Option<String>,
        classification: Option<Classification>,
        attachments: Vec<ContentId>,
    ) -> Result<SpanId> {
        let channel_loop = self.channel_loop()?;
        let not_found = ChannelError::MessageNotFound { message, channel: self.channel_id };
        let (original, thread) = channel_loop.said_in(message).await.ok_or(not_found)?;
        if original.sender_id != self.id {
            let refused = ActionType::Authored {
                what: "message",
                verb: Verb::Update,
                author: original.sender_id,
                holder: &channel_loop.security_attributes(),
            }
            .refused();
            return Err(ChannelError::Forbidden {
                action: "modifying a message of",
                channel: self.channel_id,
                refused,
            }
            .into());
        }
        let classification = classification.unwrap_or_else(|| original.classification.clone());
        let attachments = self.participant_runtime.attachment_manager().named(
            self.id,
            self.channel_id,
            &attachments,
            &original.attachments,
        )?;
        let mut modified =
            Message { content, attachments, classification, timestamp: Utc::now(), ..original };
        // Resolved as the channel will, where it was said, for the actor shows its own message
        // before (issue 220).
        modified.resolve_mentions(&channel_loop.mentions(), &channel_loop.taking_part_in(thread));
        let span_id = SpanId::new();
        self.send(self.in_line(ActorEvent::MessageModified(modified), span_id)).await?;
        Ok(span_id)
    }

    /// Takes this user's message `message` back (issue 234): it keeps its place, without what it
    /// said, and the agents are no longer given it. Whether they may (`DeleteMessage`) is the
    /// channel's to decide, as for `modify_message`. Not a deletion: what was said stays in the
    /// record of every participant that heard it.
    ///
    /// # Errors
    /// An error if the channel is gone. Whether the message is there and can be taken back the
    /// channel decides as it admits the revocation (issue 567).
    pub async fn revoke_message(&self, message: MessageId) -> Result<SpanId> {
        let span_id = SpanId::new();
        self.send(self.in_line(ActorEvent::MessageRevoked { message, at: Utc::now() }, span_id))
            .await?;
        Ok(span_id)
    }

    /// Reclassifies the message `message` as `classification` (issues 133, 239): its author's own,
    /// or any in a channel this user owns, never above the channel - the channel's to decide as it
    /// admits the reclassification (`ReclassifyMessage`, the flow), as for `send_message`. Recorded
    /// wherever the message is held, so that the agents' next turns are labelled by it as it
    /// stands. Nobody is asked to respond.
    ///
    /// Returns the `span_id` of the envelope, as `send_message` does.
    ///
    /// # Errors
    /// An error if the channel is gone. Whether the message is there and can be reclassified the
    /// channel decides as it admits the reclassification (issue 567).
    pub async fn reclassify_message(
        &self,
        message: MessageId,
        classification: Classification,
    ) -> Result<SpanId> {
        let span_id = SpanId::new();
        self.send(
            self.in_line(ActorEvent::MessageReclassified { message, classification }, span_id),
        )
        .await?;
        Ok(span_id)
    }

    /// Asks the agent that said `message` to answer again instead of it (issue 234), in the
    /// thread it was said in (issue 602). Whether this user may ask it (`RetryChannel`, whoever
    /// may read the channel) is the channel's to decide as it admits the request, as for
    /// `send_message`; it goes to that agent alone: whether it can answer again is the agent's to
    /// decide, by its own transcript, and it says so with `RetryAccepted` or `RetryRefused` -
    /// this returns once the request is on its way. No `WakeupRequested` goes ahead of it - that
    /// would wake every agent -; the channel wakes the one it asks, as for a nudge (issue 567).
    ///
    /// Returns the `span_id` of the envelopes, as `send_message` does.
    ///
    /// # Errors
    /// `ChannelError::MessageNotFound` if the channel has no such message; an error if the channel
    /// is gone. Whether it was taken back, and whether an agent of the channel said it, the channel
    /// decides as it admits the request (issue 567).
    pub async fn request_retry(&self, message: MessageId) -> Result<SpanId> {
        let channel_loop = self.channel_loop()?;
        let not_found = ChannelError::MessageNotFound { message, channel: self.channel_id };
        let (said, thread) = channel_loop.said_in(message).await.ok_or(not_found)?;
        self.send_retry(RetryTarget::Message(message), said.sender_id, thread).await
    }

    /// Asks the agent `author` to answer again instead of its answer under way, its turn `turn`
    /// (issue 235), in the thread the turn runs or ran in (issue 602). Whether this user may ask it
    /// (`RetryChannel`), whether `author` is an agent of the channel, and whether the turn can be
    /// answered again - the turn under way, or the agent's last turn given up for a failure or a
    /// lowering, with nothing after it (issue 259) - the channel decides as it admits the request,
    /// and tells the user if it does not (`EventRejected`, issue 567). The channel ends a turn
    /// under way as it delivers the request - if it is still the one under way, else it drops it -
    /// and the agent answers anew with `RetryAccepted`; this returns once the request is on its
    /// way, as `request_retry` sends it.
    ///
    /// # Errors
    /// An error if the channel is gone.
    pub async fn request_retry_of_turn(&self, author: ActorId, turn: TurnId) -> Result<SpanId> {
        let channel_loop = self.channel_loop()?;
        let thread = channel_loop.retryable_turn(author, turn).await;
        self.send_retry(RetryTarget::Turn(turn), author, self.in_thread(thread)).await
    }

    /// Asks `participant` - an agent, another user, any actor of the channel - to respond to the
    /// conversation as it stands in `thread` - its line if `None` (issue 602) -, routed by that
    /// thread's moderator (issue 278), without a message: a `NudgeRequested`, which the moderator
    /// turns into the request to `participant` alone. An agent answers it in a turn with this
    /// user's authority - or, asked as a turn of its own in this user's authority ends, finds it
    /// answered by that turn (issue 567); a user is shown it. It asks nothing of the policy: an
    /// `@`-mention in a message asks the same. Whether `participant` takes part in `thread` is the
    /// channel's to decide as it admits the request. No `WakeupRequested` goes ahead of it - that
    /// would wake every agent -; the channel wakes the one it asks, and ends being quiet for it.
    ///
    /// Returns the `span_id` of the envelope, as `send_message` does.
    ///
    /// # Errors
    /// `ChannelError::NudgesItself` if `participant` is this user; an error if
    /// the channel is gone.
    pub async fn request_response(
        &self,
        participant: ActorId,
        thread: Option<ThreadId>,
    ) -> Result<SpanId> {
        if participant == self.id {
            return Err(ChannelError::NudgesItself { participant, channel: self.channel_id }.into());
        }
        let span_id = SpanId::new();
        let nudge = ActorEvent::NudgeRequested { participant };
        self.send(self.envelope(nudge, span_id, self.in_thread(thread))).await?;
        Ok(span_id)
    }

    /// Sends the request to `author` to answer again instead of `target`, in `thread`: the channel
    /// wakes `author` alone for it, as for a nudge (issue 567). Returns the envelope's `span_id`.
    async fn send_retry(
        &self,
        target: RetryTarget,
        author: ActorId,
        thread: ThreadId,
    ) -> Result<SpanId> {
        let span_id = SpanId::new();
        let retry = ActorEvent::RetryRequested { target, author };
        self.send(self.envelope(retry, span_id, thread)).await?;
        Ok(span_id)
    }

    /// The channel this user is in, which every operation of theirs needs.
    ///
    /// # Errors
    /// An error if the channel is gone.
    fn channel_loop(&self) -> Result<Arc<ChannelLoop>> {
        self.participant_runtime
            .channel_loop()
            .ok_or_else(|| anyhow!("Channel {} is gone", self.channel_id))
    }

    /// Hands `envelope` to `run`, which shows it and forwards it into the
    /// channel (`forward`).
    async fn send(&self, envelope: Envelope) -> Result<()> {
        self.user_tx.send(Outgoing { envelope, forwarded: None }).await?;
        Ok(())
    }

    /// Hands `envelope` to `run` as `send` does, and answers what tells once `run` forwarded it
    /// into the channel's inbox (`until_forwarded`, issue 690).
    ///
    /// # Errors
    /// An error if the actor's queue is closed - its run over.
    async fn queue_forwarded(&self, envelope: Envelope) -> Result<oneshot::Receiver<()>> {
        let (forwarded, forwarding) = oneshot::channel();
        self.user_tx.send(Outgoing { envelope, forwarded: Some(forwarded) }).await?;
        Ok(forwarding)
    }

    /// Waits until `run` forwarded what `forwarding` tells of into the channel's inbox (issue
    /// 690): taken in by the channel before whatever the caller then asks of it, since the
    /// channel takes what it is sent before the changes it is asked for. Nothing waits once the
    /// run is over: its end drops what is still queued (`EndOfRun`), and the actor's end is waited
    /// on beside it.
    ///
    /// # Errors
    /// An error if the actor ended before it forwarded it.
    async fn until_forwarded(&self, forwarding: oneshot::Receiver<()>) -> Result<()> {
        let never = || anyhow!("The actor of {} ended before it forwarded it", self.id());
        tokio::select! {
            biased;
            forwarded = forwarding => forwarded.map_err(|_| never()),
            () = self.ended.cancelled() => Err(never()),
        }
    }

    /// Shows `shown` to whoever follows this actor. An error only says that
    /// nobody does.
    fn show(&self, shown: Shown) {
        let _ = self.outbox.send(shown);
    }

    /// Begins the run and shows it - unless the actor was ended before it
    /// ran. Returns whether it began.
    fn begin_run(&self) -> bool {
        let mut run = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        if *run != Run::Before {
            return false;
        }
        *run = Run::Running;
        self.show(Shown::Started);
        true
    }

    /// Ends the run and shows it, if it stands at `from`: an actor ended
    /// while it runs shows its end once its task has, after everything it
    /// showed; one ended before it ran, at once.
    fn end_run(&self, from: Run) {
        let mut run = self.run.lock().unwrap_or_else(PoisonError::into_inner);
        if *run == from {
            *run = Run::Over;
            self.show(Shown::Ended);
        }
    }

    /// This user's part in an approval, now - by their rule `by_rule` if
    /// one answers for them (issue 419).
    fn decision(&self, by_rule: Option<ApprovalRuleId>) -> ApprovalDecision {
        ApprovalDecision { by: self.id(), name: self.name().to_string(), by_rule, at: Utc::now() }
    }

    /// The answer the user's rules give to the approval `asked`, which `envelope` carries (issue
    /// 13), as an envelope of this user's - the way a click would be sent, carrying the rule.
    /// `None` if the approver did not ask, no rule of the user's may answer it at all
    /// (`Asked::may_be_answered_by_a_rule_of`), none of theirs applies, one only asks - a rule that
    /// denies, of a command line it cannot judge (issue 247) -, or they may not approve the agent's
    /// calls here - the approver would leave their answer out. That is offering, as a client asks
    /// it to show its buttons, not permitting: the approver asks it again as it counts the answer
    /// (issue 304, rule 5).
    async fn answer_by_rule(
        &self,
        envelope: &Envelope,
        asked: &Asked<Approval>,
    ) -> Option<Envelope> {
        if !asked.may_be_answered_by_a_rule_of(self.user.id()) {
            return None;
        }
        if !matches!(envelope.context.sender_id, ActorId::Approver(_)) {
            return None;
        }
        let (rule_id, decision) = {
            let profile = self.user.profile();
            let (rule, decision) = ApprovalRule::decide(
                profile.approval_rules(),
                &asked.tool_call,
                asked.session_id,
                asked.channel_id,
                Utc::now(),
            )?;
            (rule.id, decision)
        };
        if decision == RuleDecision::Ask {
            return None;
        }
        let agent = match self.participant_runtime.agent_attributes(asked.agent_id).await {
            Ok(attributes) => attributes,
            Err(e) => {
                warn!("UserActor {} cannot read agent {}: {}", self.id(), asked.agent_id, e);
                return None;
            }
        };
        let running = self.participant_runtime.channel_loop()?;
        if !running.may_approve(self.user.id(), &agent, ActorId::User(self.user.id())).await {
            debug!(
                rule = %rule_id,
                "UserActor {} may not approve the calls of agent {}; its rule does not answer",
                self.id(),
                asked.agent_id
            );
            return None;
        }
        let approved = decision == RuleDecision::Allow;
        info!(
            rule = %rule_id,
            approved,
            "UserActor {} answers approval {} by a rule",
            self.id(),
            asked.id
        );
        let decision = self.decision(Some(rule_id));
        self.open_inquiries.answered_approval(asked.id);
        let answer = Answer::Approval { approved, decision };
        let answer = ActorEvent::InquiryAnswered { id: asked.id, answer };
        Some(self.envelope(answer, envelope.context.span_id, envelope.context.thread_id))
    }

    /// Issues the user command `line` - the line after the slash - on behalf of this user (issue
    /// 28), in `thread` - the line if `None` (issue 602): where what it sends happens. A person's
    /// line is issued by their actor; an agent invokes the session's operations by its calls.
    ///
    /// A command of the channel - the one `line` begins with, by its name or an alias, as this user
    /// may see it (`SessionOperationsReader::begun_by`, issues 560, 645) - is invoked by its name
    /// with the arguments the rest of the line gives it (`SessionOperationsWriter::invoke`), and
    /// answers this user alone, the whole channel, or by the call it recorded
    /// (`CommandVisibility`); for the whole channel this actor announces it as a `CommandExecuted`,
    /// in its own name, by the command's name, whichever it was issued by. The answer is returned
    /// but for one that answers by its call - a call they made (`record_call`, issues 587, 690),
    /// which enters the history as theirs with its result, how it failed included, and which tells
    /// them nothing beside it. A line no command of the session's set begins, as this user sees
    /// them, is looked for among the agents of the channel (`request_command`, issue 269). A
    /// channel-wide answer enters the history with its announcement (issue 417), a private one does
    /// not.
    ///
    /// A command is said in its thread, as a message is: it runs only where the user may say
    /// something (`ChannelLoop::require_may_say`, issue 690) - a thread open in the channel, its
    /// circle theirs to speak in -, asked before it is looked for, so that in one closed, one the
    /// channel does not have, or a closed circle they are outside of, it fails as a message there
    /// does, having done nothing.
    ///
    /// # Errors
    /// `ChannelError::ThreadNotOpen` for a thread closed or not the channel's, `ClosedCircle` for
    /// one whose circle is closed to the user; a `CommandError` if
    /// the line is empty, or the command is unknown, refused or fails - not where it answers by the
    /// call it recorded, whose result tells how it failed -; an error if the channel is gone.
    pub async fn execute_command(
        &self,
        thread: Option<ThreadId>,
        line: &str,
    ) -> Result<CommandReply> {
        if line.trim().is_empty() {
            return Err(CommandError::Empty.into());
        }
        let channel = self.channel_loop()?;
        let thread = self.in_thread(thread);
        channel.require_may_say(self.id(), thread)?;
        let operations = self.operations(&channel);
        let Some((command, args)) = operations.begun_by(line).await else {
            return self.request_command(&channel, thread, line).await;
        };
        let name = &command.name;
        debug!("UserActor {} runs /{}", self.id, name);
        let arguments = read_arguments(&command, args)?;
        let invoked = InvokedIn { thread, turn_call: None };
        let output = operations.invoke(name, &arguments, invoked).await?;
        if output.visibility == CommandVisibility::Channel {
            let event = ActorEvent::CommandExecuted {
                command: name.to_string(),
                args: args.to_string(),
                output: output.text.clone(),
                to: None,
                turn_id: None,
            };
            self.send(self.envelope(event, SpanId::new(), thread)).await?;
        }
        // One that records its call answers by that call alone (issue 690).
        let told = (output.visibility != CommandVisibility::Call).then_some(output.text);
        Ok(CommandReply {
            command: name.to_string(),
            output: told,
            visibility: output.visibility,
            span_id: None,
        })
    }

    /// What a line that no agent of `channel` in `thread` carries out is refused with: where it
    /// could be an agent's operation and names one agent there that carries out no operation this
    /// user may invoke - an external agent carries out none (issue 645) -, that it does not;
    /// otherwise the command is unknown. A line that is the session's as this user sees it
    /// (`SessionOperations::begins`) - begun by one of the commands they may see, or by one of
    /// their groups - is not refused as an agent's; one begun by a command they may not see is
    /// answered as one no command begins, so that a hidden command cannot be found by trying
    /// names. Whom it names is the word after the operation, as `addressed` reads it; the agent
    /// carries out none for this user, so the operation is taken to be the words before the first
    /// handle, as long as they may be an operation's name.
    async fn carried_out_by_none(
        &self,
        channel: &Arc<ChannelLoop>,
        thread: ThreadId,
        line: &str,
    ) -> CommandError {
        let command = first_word(line).to_string();
        if self.operations(channel).begins(line).await {
            return CommandError::Unknown(command);
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let handle = words
            .iter()
            .position(|word| word.starts_with('@'))
            .filter(|&at| at > 0 && OperationName::new(words[..at].join(" ")).is_ok())
            .map(|at| words[at]);
        let Some(handle) = handle.filter(|handle| !is_group_handle(&handle_of(handle))) else {
            return CommandError::Unknown(command);
        };
        match channel.agents_named_in(handle, thread).as_slice() {
            [one] if channel.commands_of(one.id, &self.security_context()).await.is_empty() => {
                let reason = format!("{handle} carries out no operation you may invoke here");
                CommandError::InvalidArguments { command, reason }
            }
            _ => CommandError::Unknown(command),
        }
    }

    /// Asks agents of `channel` to carry out the command `line` begins with, in `thread` (issues
    /// 269, 602), by its name or an alias, as each agent's commands split the line (issue 560).
    /// What follows the command begins with whom: `@handle` names one agent, `@all` - or another
    /// group handle, as a mention (issue 401) - every agent here that carries the command out;
    /// the rest is the command's. Whom it names is found among the agents that take part in
    /// `thread` and carry it out as this user may invoke them (`ChannelLoop::agent_commands`,
    /// `InvokeOperation`) - offering, which asks nothing of the agent's queue. Whether this user
    /// may invoke it is asked again at the channel's door; a rejection is its `EventRejected`
    /// (issue 516). Sent as `CommandRequested`, by the command's name, one
    /// per agent under one span, through this actor's transport; no wakeup ahead of it - a
    /// sleeping agent carries a command out asleep.
    ///
    /// # Errors
    /// `CommandError::Unknown` if no agent here carries it out as this user sees it, or
    /// `InvalidArguments` where the line names one that carries out none (`carried_out_by_none`);
    /// `InvalidArguments` if the line names no agent that does, or names several that do; an error
    /// if a request cannot be sent.
    async fn request_command(
        &self,
        channel: &Arc<ChannelLoop>,
        thread: ThreadId,
        line: &str,
    ) -> Result<CommandReply> {
        // Each agent that carries out a command the line begins with, with the command's name,
        // whom the line names after it and the rest, as that agent's commands split the line.
        // Of the agents that take part in the thread it is issued in (issue 602).
        let understanding: Vec<_> = channel
            .agent_commands(&self.security_context())
            .await
            .into_iter()
            .filter(|(agent, _)| channel.runs_in(agent.id, thread))
            .filter_map(|(agent, commands)| {
                let (name, after) = commands.into_iter().find_map(|command| {
                    command.strip_from(line).map(|after| (command.name, after))
                })?;
                let (whom, rest) = addressed(after);
                Some((agent, name, whom, rest.unwrap_or_default().trim_end()))
            })
            .collect();
        let Some((_, name, whom, _)) = understanding.first() else {
            return Err(self.carried_out_by_none(channel, thread, line).await.into());
        };
        let invalid =
            |reason: String| CommandError::InvalidArguments { command: name.to_string(), reason };
        let carrying: Vec<_> = understanding.iter().map(|(agent, ..)| agent).collect();
        let mut targets = Vec::new();
        for (agent, name, whom, rest) in &understanding {
            let addressed = match whom.strip_prefix('@') {
                Some(group) if is_group_handle(&handle_of(group)) => true,
                Some(_) => match named(carrying.clone(), whom, |m| &m.name).as_slice() {
                    [one] => one.id == agent.id,
                    [] => false,
                    several => {
                        let several: Vec<String> =
                            several.iter().map(|m| m.name.to_string()).collect();
                        let reason =
                            format!("'{whom}' names several agents here: {}", names(&several));
                        return Err(invalid(reason).into());
                    }
                },
                None => false,
            };
            if addressed {
                targets.push((agent.id, name, *rest));
            }
        }
        if targets.is_empty() {
            let handles: Vec<String> = understanding
                .iter()
                .filter_map(|(agent, _, _, _)| agent.handle.as_ref())
                .map(|h| format!("@{h}"))
                .collect();
            let reason = match whom.starts_with('@') {
                true => format!(
                    "{whom} does not carry it out here; name {}, or @all",
                    handles.join(", ")
                ),
                false => format!("name the agent: {}, or @all", handles.join(", ")),
            };
            return Err(invalid(reason).into());
        }
        let span_id = SpanId::new();
        for (agent, name, args) in &targets {
            let event = ActorEvent::CommandRequested {
                command: name.to_string(),
                args: args.to_string(),
                agent: *agent,
            };
            self.send(self.envelope(event, span_id, thread)).await?;
        }
        Ok(CommandReply {
            command: name.to_string(),
            output: None,
            visibility: CommandVisibility::Private,
            span_id: Some(span_id),
        })
    }

    /// The commands this user may see in the channel, e.g. for completion; none once the channel
    /// is gone.
    pub async fn visible_commands(&self) -> Vec<OperationDescription> {
        let Ok(channel) = self.channel_loop() else { return Vec::new() };
        self.operations(&channel).operations().await
    }

    /// The operations of the session as this user reaches them in `channel`.
    pub(crate) fn operations(&self, channel: &Arc<ChannelLoop>) -> SessionOperations<'_> {
        let executor = Arc::clone(self.participant_runtime.command_executor());
        SessionOperations::of_person(self, Arc::clone(channel), executor)
    }

    /// Hands `maybe_event` to whoever watches, and answers an approval that a rule of the user's
    /// answers (issue 13): sent as the user's own answer would be, and shown to the user as theirs.
    /// Keeps what waits for the user: the inquiries shown to them, until who decides them ends them
    /// (issue 594). `true` once the actor is to end - its inbox
    /// closed, or the channel is gone.
    async fn handle_actor_envelope(
        &self,
        maybe_event: Option<Envelope>,
        tx: &dyn EventSender,
    ) -> bool {
        let Some(event) = maybe_event else { return true };
        debug!("UserActor {} received {}", self.id(), event.describe());
        let answer = match &event.event {
            ActorEvent::InquiryPut { inquiry, .. } => {
                let (by, thread) = (event.context.sender_id, event.context.thread_id);
                let answered = self.open_inquiries.put(inquiry, by, thread);
                match inquiry {
                    Inquiry::Approval(asked) if !answered => {
                        self.answer_by_rule(&event, asked).await
                    }
                    _ => None,
                }
            }
            ActorEvent::InquiryDecided { verdict, .. } => {
                self.open_inquiries.decided(verdict.id);
                None
            }
            ActorEvent::InquiryClosed { id, .. } => {
                self.open_inquiries.closed(*id, event.context.sender_id);
                None
            }
            _ => None,
        };
        self.show(Shown::Envelope(event));
        match answer {
            Some(answer) => !self.forward(answer, tx).await,
            None => false,
        }
    }

    /// Forwards what the user sent into the channel, and shows it to those who follow this actor
    /// first, so that why the channel did not let it in (`EventRejected`, issue 304) always follows
    /// it: the channel sends nothing back to its sender, so as an agent takes its own messages in
    /// itself, this actor shows what its user says itself (issue 220) - all but the requests to
    /// wake the channel and to nudge an agent (issue 278), which are not said to anyone, and
    /// answers to questions, which are for the tool asking alone (issue 165): their closing tells
    /// the user's frontends that they were answered. Shown here rather than when it is queued, so
    /// that it falls within the run it is said in (issue 386).
    ///
    /// `false` once the channel's inbox is gone - the only way the
    /// in-memory transport fails - and with it the channel: the actor then
    /// ends (issue 79).
    async fn forward(&self, envelope: Envelope, tx: &dyn EventSender) -> bool {
        debug!(
            span_id = %envelope.context.span_id,
            "UserActor {} sends {}",
            self.id(),
            envelope.event.kind()
        );
        if !matches!(
            envelope.event,
            ActorEvent::WakeupRequested
                | ActorEvent::NudgeRequested { .. }
                | ActorEvent::InquiryAnswered { answer: Answer::Responses { .. }, .. }
        ) {
            self.show(Shown::Envelope(envelope.clone()));
        }
        match tx.send(envelope).await {
            Ok(()) => true,
            Err(TransportError::Closed) => {
                info!("UserActor {} ends: its channel is gone", self.id());
                false
            }
            Err(e) => {
                warn!("UserActor {} could not forward a message: {}", self.id(), e);
                true
            }
        }
    }
}

/// Where the run of a user's actor stands (issue 386).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    Before,
    Running,
    Over,
}

/// The end of the actor's task, however it ends - also when it is aborted
/// with its channel: the queue closes, so that what the user sends to a
/// stopped channel fails at once instead of filling a queue nobody reads
/// (issue 90), and whoever follows the actor is told, after everything it
/// showed (issue 386).
struct EndOfRun<'a> {
    queue: MutexGuard<'a, Receiver<Outgoing>>,
    actor: &'a UserActor,
}

/// What the user sends, queued for `run` to show and forward (`UserActor::send`), and whom to tell
/// once it is forwarded, where someone waits for it (`UserActor::until_forwarded`).
struct Outgoing {
    envelope: Envelope,
    forwarded: Option<oneshot::Sender<()>>,
}

impl Drop for EndOfRun<'_> {
    /// Closes the queue and drops what is still in it, so that nobody waits for it to be
    /// forwarded (`UserActor::until_forwarded`).
    fn drop(&mut self) {
        self.queue.close();
        while self.queue.try_recv().is_ok() {}
        self.actor.ended.cancel();
        self.actor.end_run(Run::Running);
    }
}

impl UserActor {
    /// The context this user acts in, here: what the commands they run and
    /// what they ask of the channel are checked in. What they send is
    /// admitted in the context the channel builds for them (issue 516).
    pub(crate) fn security_context(&self) -> SecurityContext {
        self.participant_runtime.acting_for(self.id)
    }
}

/// A call a user made themselves, sent as their message as the command they made it with began
/// (`UserActor::send_call`, issue 690), its result still to come: sent as a message of its own
/// once it is known (`answer`), as a model's turn sends its results - or, dropped before, as
/// interrupted, as a model's call is answered whose turn ended while it ran.
pub(crate) struct CallUnderWay {
    user_tx: Sender<Outgoing>,
    /// The user's context in the thread the call was made in, in its span.
    answering: Answering,
    call: ToolCall,
    started_at: DateTime<Utc>,
    /// The channel's classification as the call was made: that of every message of a result it
    /// sends, and what an interrupted result is classified as.
    classification: Classification,
    answered: bool,
}

impl CallUnderWay {
    /// Sends the call's result: `content`, classified `classification`, ended as `status`.
    ///
    /// # Errors
    /// An error if the channel is gone.
    pub async fn answer(
        mut self,
        status: ToolResultStatus,
        content: String,
        classification: Classification,
    ) -> Result<()> {
        let envelope = self.result(status, content, classification);
        self.user_tx.send(Outgoing { envelope, forwarded: None }).await?;
        self.answered = true;
        Ok(())
    }

    /// The classification of the channel the call was made in, as it was made: that of every
    /// message of a result it sends.
    pub fn classification(&self) -> &Classification {
        &self.classification
    }

    /// The message carrying the call's result - `content`, classified `classification`, ended as
    /// `status` -, the user's, without words.
    fn result(
        &self,
        status: ToolResultStatus,
        content: String,
        classification: Classification,
    ) -> Envelope {
        let result = ToolCallResult {
            started_at: Some(self.started_at),
            finished_at: Some(Utc::now()),
            ..ToolCallResult::of(&self.call, status, content, classification)
        };
        let context = &self.answering.event_context;
        let msg = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![result],
            id: MessageId::new(),
            sender_id: context.sender_id,
            sender_name: context.sender_name.clone(),
            ..Message::new(self.classification.clone())
        };
        self.answering.envelope(ActorEvent::CompleteMessageGenerated(msg))
    }
}

impl Drop for CallUnderWay {
    /// Answers a call dropped before its result as interrupted (`ToolResultStatus::Interrupted`):
    /// what it did before is done, whether it took effect unknown. A drop cannot wait, so the
    /// answer is sent by a task of its own on the runtime it was dropped in; where none runs - the
    /// program ending -, it is logged, and the call stays unanswered in the history.
    fn drop(&mut self) {
        if self.answered {
            return;
        }
        let status = ToolResultStatus::Interrupted;
        let result = self.result(status, status.as_content(None), self.classification.clone());
        let call = self.call.id.clone();
        match Handle::try_current() {
            Ok(runtime) => {
                let user_tx = self.user_tx.clone();
                runtime.spawn(async move {
                    let outgoing = Outgoing { envelope: result, forwarded: None };
                    if let Err(e) = user_tx.send(outgoing).await {
                        warn!("The interrupted call {:?} could not be answered: {}", call, e);
                    }
                });
            }
            Err(_) => warn!("The interrupted call {:?} is left unanswered: no runtime runs", call),
        }
    }
}

#[async_trait]
impl Actor for UserActor {
    fn id(&self) -> ActorId {
        self.id
    }

    fn name(&self) -> Name {
        self.user.load().username.clone()
    }

    /// With the introduction of their profile as it is now.
    fn describe(&self) -> ActorDescription {
        ActorDescription {
            id: self.id,
            name: self.name(),
            introduction: self.user.profile().introduction.clone(),
        }
    }

    /// The whole channel: a person's frontend shows it all and sorts it by thread.
    fn takes(&self) -> Takes {
        Takes::Channel
    }

    /// Ends the actor: its channel stops (issue 377). Its task ends, which
    /// it tells whoever follows it; it holds nothing to keep.
    fn stop(&self) {
        self.ended.cancel();
        self.end_run(Run::Before);
    }

    /// Ends the actor: it left the channel (issue 46). Its task ends, which
    /// it tells whoever follows it.
    fn end(&self) {
        self.ended.cancel();
        self.end_run(Run::Before);
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |_| true
    }

    async fn run(&self, mut rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()> {
        let queue = self
            .user_rx
            .try_lock()
            .map_err(|_| anyhow!("UserActor {} is already running", self.id()))?;
        let mut run = EndOfRun { queue, actor: self };
        // Shown before anything of the run, which follows it.
        if !self.begin_run() {
            return Ok(());
        }

        info!("UserActor {} is starting", self.id());
        // What waits for the user as it was announced last (issue 594): nothing as the run begins.
        let mut announced = 0;
        // Until the channel closes this actor's inbox - the user left, or
        // the channel stopped - or the actor is told to stop.
        loop {
            tokio::select! {
                maybe_event = rx.recv() => {
                    if self.handle_actor_envelope(maybe_event, &*tx).await { break }
                }
                Some(Outgoing { envelope, forwarded }) = run.queue.recv() => {
                    if !self.forward(envelope, &*tx).await { break }
                    if let Some(forwarded) = forwarded {
                        let _ = forwarded.send(());
                    }
                }
                _ = self.ended.cancelled() => break,
            }
            self.announce_waiting(&mut announced);
        }
        info!("UserActor {} has finished", self.id());
        Ok(())
    }
}

/// What the tests do with a user's actor past its own API: follow the channel as the user, past
/// the views, and hand it what the channel would route to it.
#[cfg(any(test, feature = "test-support"))]
impl UserActor {
    /// Follows the channel as this user, from now on: see `ChannelWatch`. For tests alone: whoever
    /// follows a channel does so through the views, as the user, where the channel lists them
    /// (`ChannelView::user_follow`).
    pub fn watch(&self) -> ChannelWatch {
        ChannelWatch::of(&self.outbox)
    }

    /// Takes `envelope` in as if the channel had routed it to this actor: shown to whoever follows
    /// it, a question or an approval of the approver kept as open. What the actor would send for
    /// it - the answer of a rule of the user's to an approval - goes nowhere, and the actor takes
    /// the channel for gone; so answers whether the actor would end.
    pub async fn take_in_as_routed(&self, envelope: Envelope) -> bool {
        self.handle_actor_envelope(Some(envelope), &testing::nowhere()).await
    }
}

/// What the tests of a user's actor and its block for tests share.
#[cfg(any(test, feature = "test-support"))]
mod testing {
    use crate::session::transport::memory::InMemoryEventSender;
    use tokio::sync::mpsc;

    /// Where what an actor sends goes when nothing is to come of it.
    pub(super) fn nowhere() -> InMemoryEventSender {
        InMemoryEventSender::new(mpsc::channel(1).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::{ChannelRuntime, Kernel};
    use crate::session::actor::outbox::OUTBOX_CAPACITY;
    use crate::session::actor::user::testing::nowhere;
    use crate::session::channel::build_channel;
    use crate::session::testing::test_kernel;
    use crate::session::transport::memory::{InMemoryEventReceiver, InMemoryEventSender};
    use caelumora_domain::actor::{EventContext, Rejection};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::ApprovalStatus;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::event::GlobalEvent;
    use caelumora_domain::inquiry::testing::make_asked_questions;
    use caelumora_domain::question::{QuestionError, Questions, Response};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_store::testing::record_users;
    use std::iter;
    use std::time::Duration;
    use tokio::task;
    use tokio::time;

    /// A user's actor, with the channel it is in - to be kept while the
    /// actor is used: the actor's runtime holds it weakly.
    async fn user_actor() -> (UserActor, Arc<ChannelLoop>) {
        user_actor_of(test_kernel()).await
    }

    /// A user's actor of `kernel`, as `user_actor`.
    async fn user_actor_of(kernel: Arc<Kernel>) -> (UserActor, Arc<ChannelLoop>) {
        let session_id = SessionId::new();
        let channel = make_channel(session_id, "main");
        let user = make_user("alice");
        let channel_runtime = ChannelRuntime::outside_a_session(
            Arc::clone(&kernel),
            bare_session(session_id),
            channel,
        );
        let channel_loop = build_channel(channel_runtime.clone()).await.unwrap();
        let participant_runtime = channel_runtime.new_participant_runtime(ActorId::User(user.id));
        record_users(kernel.entity_stores(), &[&user]).await;
        let actor = UserActor::new(
            kernel.user_manager().controller(&SecurityContext::system(), user.id).await.unwrap(),
            participant_runtime,
        )
        .await
        .unwrap();
        (actor, channel_loop)
    }

    /// Issue 690: a call queued for an actor that ends before its run forwards it - here stopped
    /// before it ran - fails the command that sent it rather than keep it waiting: nothing waits
    /// on the queue once the run is over.
    #[tokio::test]
    async fn a_call_queued_for_an_actor_that_ends_fails_and_does_not_wait() {
        let (actor, channel) = user_actor().await;
        let call = make_tool_call("run_command");
        let sending = actor.send_call(MessageId::new(), ThreadId::line(channel.id()), call);
        let stopping = async {
            task::yield_now().await;
            actor.stop();
        };
        let (sent, ()) = tokio::join!(time::timeout(Duration::from_secs(5), sending), stopping);
        let refused = sent.expect("it does not wait").err().expect("it fails");
        assert!(refused.to_string().contains("ended before it forwarded it"), "{refused}");
    }

    fn envelope_from(sender: ActorId) -> Envelope {
        let context =
            EventContext::new(Default::default(), Default::default(), sender, "agent".to_string());
        Envelope::new(context, ActorEvent::ResponseStarted { turn_id: TurnId::new() })
    }

    #[tokio::test]
    async fn send_message_asks_for_a_wakeup_and_returns_the_span_of_all_its_envelopes() {
        let (actor, channel) = user_actor().await;
        let actor = Arc::new(actor);
        let (_inbox, rx) = mpsc::channel(1);
        let (output, mut channel_inbox) = mpsc::channel(10);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });

        let span_id =
            actor.send_message(None, Some("hello".to_string()), None, Vec::new()).await.unwrap();

        let wakeup = channel_inbox.recv().await.expect("WakeupRequested");
        let complete = channel_inbox.recv().await.expect("CompleteMessageGenerated");
        assert!(
            matches!(wakeup.event, ActorEvent::WakeupRequested),
            "the wakeup first, so that the agents are awake when the message comes"
        );
        assert!(
            matches!(
                &complete.event,
                ActorEvent::CompleteMessageGenerated(m) if m.turn_id.is_none()
            ),
            "said outside of any turn, answered by itself (issue 258)"
        );
        let more = time::timeout(Duration::from_millis(100), channel_inbox.recv()).await;
        assert!(more.is_err(), "and nothing else: there is no turn to end");
        for envelope in [&wakeup, &complete] {
            assert_eq!(envelope.context.span_id, span_id, "one user action, one span");
            assert_eq!(envelope.context.sender_id, actor.id());
            assert_eq!(envelope.context.channel_id, channel.id());
        }
        assert_ne!(wakeup.context.event_id, complete.context.event_id, "two events, two event ids");
        actor.stop();
        running.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_actor_shows_its_own_messages_to_those_who_follow_it_within_its_run() {
        let (actor, _channel) = user_actor().await;
        let actor = Arc::new(actor);
        let mut following = actor.watch();
        let (_inbox, rx) = mpsc::channel(1);
        let (output, mut channel_inbox) = mpsc::channel(10);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });
        assert!(
            matches!(following.next().await, Ok(Shown::Started)),
            "its run begins first (issue 386)"
        );

        actor.send_message(None, Some("hello".to_string()), None, Vec::new()).await.unwrap();
        for _ in ["WakeupRequested", "CompleteMessageGenerated"] {
            channel_inbox.recv().await.expect("forwarded");
        }
        let shown: Vec<&str> =
            iter::from_fn(|| following.try_recv().ok().flatten()).map(|e| e.event.kind()).collect();
        assert_eq!(
            shown,
            ["CompleteMessageGenerated"],
            "what it said, as it forwarded it, not the request to wake the channel (issue 220)"
        );

        actor.answer(Default::default(), InquiryReply::Approval { approved: true }).await.unwrap();
        channel_inbox.recv().await.expect("forwarded");
        assert_eq!(
            following.try_recv().ok().flatten().map(|e| e.event.kind()),
            Some("InquiryAnswered"),
            "everything it sends"
        );

        actor.stop();
        running.await.unwrap().unwrap();
        assert!(
            matches!(following.next().await, Ok(Shown::Ended)),
            "and its end, after everything it showed"
        );
    }

    #[tokio::test]
    async fn an_actor_ended_before_it_ran_shows_its_end_alone() {
        let (actor, _channel) = user_actor().await;
        let mut following = actor.watch();
        actor.end();
        assert!(
            matches!(following.next().await, Ok(Shown::Ended)),
            "its followers are told at once (issue 386)"
        );
        let ran = actor
            .run(Box::new(InMemoryEventReceiver::new(mpsc::channel(1).1)), Box::new(nowhere()))
            .await;
        let more = time::timeout(Duration::from_millis(100), following.next()).await;
        assert!(ran.is_ok() && more.is_err(), "and nothing more: it does not run");
    }

    #[tokio::test]
    async fn a_user_actor_whose_channel_is_gone_ends_without_an_error() {
        use crate::session::transport::{InMemoryEventReceiver, InMemoryEventSender};
        let (actor, _channel) = user_actor().await;
        let (_inbox, rx) = mpsc::channel(1);
        let (output, channel_inbox) = mpsc::channel(1);
        drop(channel_inbox);

        actor.send_message(None, Some("hello".to_string()), None, Vec::new()).await.unwrap();
        let ended = time::timeout(
            Duration::from_secs(5),
            actor.run(
                Box::new(InMemoryEventReceiver::new(rx)),
                Box::new(InMemoryEventSender::new(output)),
            ),
        )
        .await
        .expect("the actor ends");
        assert!(ended.is_ok(), "a channel that is gone is an end, not an error: {ended:?}");
    }

    #[tokio::test]
    async fn envelopes_without_a_subscriber_are_dropped_without_blocking() {
        let (actor, _channel) = user_actor().await;
        let agent = ActorId::Agent(Default::default());
        // More than any queue would hold: must neither block nor fail.
        for _ in 0..(OUTBOX_CAPACITY * 2) {
            assert!(!actor.handle_actor_envelope(Some(envelope_from(agent)), &nowhere()).await);
        }
        assert!(
            actor.handle_actor_envelope(None, &nowhere()).await,
            "a closed input ends the actor"
        );
    }

    /// A question of an agent, put to `addressee`, as the agent's actor routes it.
    fn asked_of(addressee: ActorId) -> (Asked<Questions>, Envelope) {
        let asked =
            make_asked_questions(SessionId::new(), ChannelId::new(), AgentId::new(), addressee);
        let mut envelope = envelope_from(ActorId::Agent(asked.agent_id));
        envelope.event =
            ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked.clone()), to: None };
        (asked, envelope)
    }

    /// Issue 602: questions are answered in the thread they were asked in, whose context they are
    /// of; a message of the user's, said elsewhere, declines nothing of them (issue 690).
    #[tokio::test]
    async fn questions_are_answered_in_the_thread_they_were_asked_in() {
        let (actor, _channel) = user_actor().await;
        let actor = Arc::new(actor);
        let (_inbox, rx) = mpsc::channel(1);
        let (output, mut channel_inbox) = mpsc::channel(10);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });
        let thread = ThreadId::new();
        let asked_there = |envelope: Envelope| {
            let context = EventContext { thread_id: thread, ..envelope.context };
            Envelope { context, ..envelope }
        };
        let (answered, asked) = asked_of(actor.id());
        assert!(!actor.handle_actor_envelope(Some(asked_there(asked)), &nowhere()).await);
        let responses = vec![Response::Text { text: "Kaya".to_string() }];
        actor.answer(answered.id, InquiryReply::Responses(responses)).await.expect("answered");
        let answer = channel_inbox.recv().await.expect("the answer");
        assert_eq!(answer.context.thread_id, thread, "where the questions were asked");

        let (_, asked) = asked_of(actor.id());
        assert!(!actor.handle_actor_envelope(Some(asked_there(asked)), &nowhere()).await);
        actor.send_message(None, Some("rather not".to_string()), None, Vec::new()).await.unwrap();
        let said = channel_inbox.recv().await.expect("the wakeup");
        assert!(matches!(said.event, ActorEvent::WakeupRequested), "no decline first");
        assert_ne!(said.context.thread_id, thread, "the message where it is said, the line");
        actor.stop();
        running.await.unwrap().unwrap();
    }

    /// Issue 690: a message of the user's declines nothing itself - the agent that asked declines
    /// its questions as it hears the message (`ToolStep::spoken`), and closes them -: what waits
    /// for the user waits on until it is closed.
    #[tokio::test]
    async fn a_message_leaves_what_waits_for_the_user_to_whoever_asked_it() {
        use caelumora_domain::approval::ApproverId;
        use caelumora_domain::inquiry::testing::make_asked_approval;
        let (actor, _channel) = user_actor().await;
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let mut put = envelope_from(ActorId::Approver(ApproverId::new()));
        put.event =
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None };
        assert!(!actor.handle_actor_envelope(Some(put), &nowhere()).await);
        let (mine, asked) = asked_of(actor.id());
        assert!(!actor.handle_actor_envelope(Some(asked), &nowhere()).await);

        actor.send_message(None, Some("rather not".to_string()), None, Vec::new()).await.unwrap();
        let ids: Vec<InquiryId> = actor.inquiries_to_answer().iter().map(Inquiry::id).collect();
        assert_eq!(ids, [approval.id, mine.id], "both wait on");
        let closed = envelope_from(ActorId::Agent(mine.agent_id));
        let closed =
            Envelope { event: ActorEvent::InquiryClosed { id: mine.id, shown_to: None }, ..closed };
        assert!(!actor.handle_actor_envelope(Some(closed), &nowhere()).await);
        let ids: Vec<InquiryId> = actor.inquiries_to_answer().iter().map(Inquiry::id).collect();
        assert_eq!(ids, [approval.id], "the questions once their agent closed them");
    }

    /// Issue 690: declining is answering - a message names the questions it declines only where
    /// its writer may answer questions in the channel (`ChannelLoop::may_answer_questions`), asked
    /// ahead; none where that is refused.
    #[tokio::test]
    async fn a_message_names_what_it_declines_only_where_its_writer_may_answer() {
        use crate::session::channel::testing::Policy;
        use crate::testing::TestKernel;
        use caelumora_security::Policies;
        use caelumora_security::{ActionType, ANSWER};
        use caelumora_store::Persistence;
        let refuse_answering = Policy(|action| {
            !matches!(
                action,
                ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == ANSWER
            )
        });
        for (kernel, named) in [
            (test_kernel(), true),
            (
                TestKernel {
                    store: Persistence::in_memory(Policies::by_default_rules(Arc::new(
                        refuse_answering,
                    ))),
                    ..Default::default()
                }
                .build(),
                false,
            ),
        ] {
            let (actor, channel) = user_actor_of(kernel).await;
            let (questions, asked) = asked_of(actor.id());
            let thread = asked.context.thread_id;
            assert!(!actor.handle_actor_envelope(Some(asked), &nowhere()).await);
            let declines = actor.declined_by_saying(&channel, thread).await;
            let expected = if named { vec![questions.id] } else { Vec::new() };
            assert_eq!(declines, expected, "named only where she may answer: {named}");
        }
    }

    /// Issue 690: a message the user may say nothing of in its thread - here one the channel does
    /// not have - fails at once, asked ahead.
    #[tokio::test]
    async fn a_message_where_the_user_may_say_nothing_fails_at_once() {
        let (actor, _channel) = user_actor().await;
        let elsewhere = Some(ThreadId::new());
        let sent = actor.send_message(elsewhere, Some("rather not".to_string()), None, Vec::new());
        let refused = sent.await.expect_err("refused");
        let refused = refused.downcast_ref::<ChannelError>();
        assert!(matches!(refused, Some(ChannelError::ThreadNotOpen { .. })), "{refused:?}");
    }

    /// Questions the user answered are theirs to answer no more as the answer is sent (issue 580),
    /// also where the channel rejects it - for a standing reason, so that asking them again would
    /// only be rejected again -, until an agent asks them anew.
    #[tokio::test]
    async fn questions_answered_are_to_answer_no_more_until_asked_anew() {
        let (actor, _channel) = user_actor().await;
        let (questions, asked) = asked_of(actor.id());
        assert!(!actor.handle_actor_envelope(Some(asked.clone()), &nowhere()).await);
        let responses = vec![Response::Text { text: "Kaya".to_string() }];
        actor
            .answer(questions.id, InquiryReply::Responses(responses.clone()))
            .await
            .expect("answered");
        assert!(actor.inquiries_to_answer().is_empty(), "answered");
        let again = actor.answer(questions.id, InquiryReply::Responses(responses)).await;
        assert!(
            matches!(
                again.expect_err("answered once").downcast_ref::<ChannelError>(),
                Some(ChannelError::Question { reason: QuestionError::NotOpen, .. })
            ),
            "not to be answered twice"
        );

        let mut rejected = envelope_from(ActorId::System);
        rejected.event = ActorEvent::EventRejected {
            rejected: "InquiryAnswered".to_string(),
            message: None,
            reason: Rejection::Forbidden,
        };
        assert!(!actor.handle_actor_envelope(Some(rejected), &nowhere()).await);
        assert!(actor.inquiries_to_answer().is_empty(), "not given back by a rejection");

        assert!(!actor.handle_actor_envelope(Some(asked), &nowhere()).await);
        let ids: Vec<InquiryId> = actor.inquiries_to_answer().iter().map(Inquiry::id).collect();
        assert_eq!(ids, [questions.id], "asked anew");
    }

    /// Issue 594: what waits for the user - the approvals the approver asks until they end or the
    /// user answers them, the questions put to them until they close or the user answers or
    /// declines them - is announced as it changes, naming the user, and only then: not for an
    /// approval asked anew, also once the user answered it (issue 603), nor for questions put to
    /// another.
    #[tokio::test]
    async fn what_waits_for_the_user_is_announced_as_it_changes() {
        use caelumora_domain::approval::{ApprovalVerdict, ApproverId};
        use caelumora_domain::channel::{Channel, WAITING_CHANGED};
        use caelumora_domain::inquiry::testing::make_asked_approval;
        let kernel = test_kernel();
        let mut announced = kernel.event_bus().subscribe_all();
        let (actor, _channel) = user_actor_of(Arc::clone(&kernel)).await;
        let actor = Arc::new(actor);
        let (inbox, rx) = mpsc::channel(10);
        let (output, _channel_inbox) = mpsc::channel(100);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });
        let changed_for = |event: &GlobalEvent| {
            event.about::<Channel>().and_then(|(_, change)| change.data::<ActorId>(WAITING_CHANGED))
        };
        let mut next_waiting = async || {
            time::timeout(Duration::from_secs(5), async {
                loop {
                    let event = announced.recv().await.expect("the bus runs");
                    if let Some(user) = changed_for(&event) {
                        return user;
                    }
                }
            })
            .await
            .expect("announced")
        };
        let approver = ActorId::Approver(ApproverId::new());
        let from = |sender, event| Envelope { event, ..envelope_from(sender) };
        let agent = AgentId::new();
        let asking = |approval: &Asked<Approval>| {
            from(
                approver,
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None },
            )
        };
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), agent);
        let asked = asking(&approval);
        let waiting = || actor.inquiries_to_answer().len();

        inbox.send(asked.clone()).await.unwrap();
        assert_eq!(next_waiting().await, actor.id(), "naming the user");
        assert_eq!(waiting(), 1, "the approval asked");
        inbox.send(asked.clone()).await.unwrap();
        let (questions, put_to_them) = asked_of(actor.id());
        let (_, put_to_another) = asked_of(ActorId::User(UserId::new()));
        inbox.send(put_to_another).await.unwrap();
        inbox.send(put_to_them).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 2, "and the questions; asked anew, or of another: unchanged");

        actor.answer(approval.id, InquiryReply::Approval { approved: true }).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 1, "answered by the user");
        inbox.send(asked).await.unwrap();
        let decided = make_asked_approval(SessionId::new(), ChannelId::new(), agent);
        inbox.send(asking(&decided)).await.unwrap();
        next_waiting().await;
        let verdict = ActorEvent::InquiryDecided {
            verdict: ApprovalVerdict::new(decided.id, agent),
            status: ApprovalStatus::Approved,
        };
        inbox.send(from(approver, verdict)).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 1, "decided");
        let closed = ActorEvent::InquiryClosed { id: questions.id, shown_to: None };
        inbox.send(from(ActorId::Agent(agent), closed)).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 0, "the questions closed");

        let withdrawn = make_asked_approval(SessionId::new(), ChannelId::new(), agent);
        inbox.send(asking(&withdrawn)).await.unwrap();
        next_waiting().await;
        let withdrawal = ActorEvent::InquiryClosed { id: withdrawn.id, shown_to: None };
        inbox.send(from(approver, withdrawal)).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 0, "withdrawn");
        let (answered, asked) = asked_of(actor.id());
        inbox.send(asked).await.unwrap();
        next_waiting().await;
        let responses = vec![Response::Text { text: "Kaya".to_string() }];
        actor.answer(answered.id, InquiryReply::Responses(responses)).await.unwrap();
        next_waiting().await;
        assert_eq!(waiting(), 0, "answered");
        let more = announced.drain().await;
        assert!(more.iter().all(|event| changed_for(event).is_none()), "nothing more announced");
        actor.stop();
        running.await.unwrap().unwrap();
    }

    /// Issue 603: the user answers an approval in the thread it was asked in, as their actor keeps
    /// it, and one it does not know in the line.
    #[tokio::test]
    async fn an_approval_is_answered_where_it_was_asked() {
        use caelumora_domain::approval::ApproverId;
        use caelumora_domain::inquiry::testing::make_asked_approval;
        let (actor, _channel) = user_actor().await;
        let actor = Arc::new(actor);
        let (_inbox, rx) = mpsc::channel(1);
        let (output, mut channel_inbox) = mpsc::channel(10);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });
        let thread = ThreadId::new();
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let mut asked = envelope_from(ActorId::Approver(ApproverId::new()));
        asked.event =
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None };
        asked.context.thread_id = thread;
        assert!(!actor.handle_actor_envelope(Some(asked), &nowhere()).await);

        actor.answer(approval.id, InquiryReply::Approval { approved: true }).await.unwrap();
        let answer = channel_inbox.recv().await.expect("the answer");
        assert_eq!(answer.context.thread_id, thread, "where it was asked");
        actor.answer(InquiryId::new(), InquiryReply::Approval { approved: true }).await.unwrap();
        let unknown = channel_inbox.recv().await.expect("the answer");
        assert_eq!(unknown.context.thread_id, ThreadId::line(actor.channel_id), "in the line");
        actor.stop();
        running.await.unwrap().unwrap();
    }

    /// Issue 603: an approval a rule of the user's answers waits for them no more as it is asked -
    /// nothing is announced -, and asked anew it is not answered by the rule again.
    #[tokio::test]
    async fn an_approval_a_rule_answers_waits_for_nobody_and_is_answered_once() {
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::approval::{ApproverId, Reach, ToolMatcher};
        use caelumora_domain::channel::{Channel, WAITING_CHANGED};
        use caelumora_domain::inquiry::testing::make_asked_approval;
        use caelumora_store::testing::stored_agent;
        let kernel = test_kernel();
        let mut announced = kernel.event_bus().subscribe_all();
        let (actor, _channel) = user_actor_of(Arc::clone(&kernel)).await;
        let theirs =
            stored_agent(kernel.entity_stores(), "helper", make_personality("helper"), actor.id())
                .await;
        let matcher = ToolMatcher { tool: "test_tool".to_string(), arguments: Default::default() };
        let rule =
            ApprovalRule::new(matcher, RuleDecision::Allow, Reach::Everywhere, None).unwrap();
        let ActorId::User(user) = actor.id() else { unreachable!("a user") };
        let hers = SecurityContext::new(actor.id());
        let controller =
            kernel.user_manager().controller(&SecurityContext::system(), user).await.unwrap();
        controller.add_approval_rule(&hers, rule).await.unwrap();
        let actor = Arc::new(actor);
        let mut watch = actor.watch();
        let (inbox, rx) = mpsc::channel(10);
        let (output, mut channel_inbox) = mpsc::channel(10);
        let running = tokio::spawn({
            let actor = Arc::clone(&actor);
            async move {
                actor
                    .run(
                        Box::new(InMemoryEventReceiver::new(rx)),
                        Box::new(InMemoryEventSender::new(output)),
                    )
                    .await
            }
        });
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), theirs.id);
        let asked = Envelope {
            event: ActorEvent::InquiryPut {
                inquiry: Inquiry::Approval(approval.clone()),
                to: None,
            },
            ..envelope_from(ActorId::Approver(ApproverId::new()))
        };

        inbox.send(asked.clone()).await.unwrap();
        let answer = time::timeout(Duration::from_secs(5), channel_inbox.recv()).await.unwrap();
        assert!(
            matches!(
                answer.map(|a| a.event),
                Some(ActorEvent::InquiryAnswered { id, answer: Answer::Approval { .. } })
                    if id == approval.id
            ),
            "answered by the rule"
        );
        // Asked anew, then something else: taken in in turn, so that once the latter is shown, the
        // former was answered or not.
        inbox.send(asked).await.unwrap();
        let after = envelope_from(ActorId::Agent(theirs.id));
        let after_id = after.context.event_id;
        inbox.send(after).await.unwrap();
        time::timeout(Duration::from_secs(5), async {
            while watch.recv().await.expect("followed").context.event_id != after_id {}
        })
        .await
        .expect("taken in");
        actor.stop();
        running.await.unwrap().unwrap();
        assert!(channel_inbox.try_recv().is_err(), "answered once");
        assert!(actor.inquiries_to_answer().is_empty(), "waiting for nobody");
        let changed = announced.drain().await.into_iter().filter(|event| {
            event.about::<Channel>().and_then(|(_, c)| c.data::<ActorId>(WAITING_CHANGED)).is_some()
        });
        assert_eq!(changed.count(), 0, "nothing announced");
    }

    #[tokio::test]
    async fn every_subscriber_receives_what_is_routed_and_a_lagging_one_loses_the_oldest() {
        let (actor, _channel) = user_actor().await;
        let agent = ActorId::Agent(Default::default());
        let (mut first, mut second) = (actor.watch(), actor.watch());

        assert!(!actor.handle_actor_envelope(Some(envelope_from(agent)), &nowhere()).await);
        assert!(
            matches!((first.try_recv(), second.try_recv()), (Ok(Some(_)), Ok(Some(_)))),
            "two tabs, both are told"
        );

        for _ in 0..(OUTBOX_CAPACITY + 10) {
            assert!(!actor.handle_actor_envelope(Some(envelope_from(agent)), &nowhere()).await);
        }
        assert!(
            matches!(first.try_recv(), Err(Lagged(10))),
            "the oldest are lost, and it learns how many"
        );
        let mut received = 0;
        while let Ok(Some(_)) = first.try_recv() {
            received += 1;
        }
        assert_eq!(received, OUTBOX_CAPACITY, "the newest are kept");
        assert!(matches!(first.try_recv(), Ok(None)), "and then nothing");
        assert!(matches!(second.next().await, Err(Lagged(10))), "as the next shown tells");
    }
}
