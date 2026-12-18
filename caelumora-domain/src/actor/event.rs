//! What happens in a channel as an actor sends it or is sent it (`ActorEvent`): messages and turns,
//! commands, asks for approvals and questions - with why an actor is asked to answer
//! (`RequestReason`), what an answer asked for again is about (`RetryTarget`), why an agent does
//! not answer again (`RetryRefused`), and why the channel did not let an event in (`Rejection`).

use super::{ActorId, ActorState};
use crate::approval::{ApprovalStatus, ApprovalVerdict};
use crate::chain::Position;
use crate::channel::{GivenBack, ThreadId, ThreadOrigin};
use crate::confidentiality::{Classification, Visibility};
use crate::digest::Digest;
use crate::inquiry::{Answer, Inquiry, InquiryId};
use crate::message::{Message, MessageId};
use crate::turn::GivenUpReason;
use crate::user::UserId;
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Not;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActorEvent {
    /// An agent's call waits for people (issue 648): `ask` put by the agent to who decides it - the
    /// approvers for an approval, the users for questions, those asked alone if they are
    /// sensitive -, and by an approver to the users - to `to` alone where it names one, a user who
    /// joined while the approval waited (issue 603).
    InquiryPut {
        inquiry: Inquiry,
        to: Option<ActorId>,
    },
    /// A person's answer to the inquiry `id`, to who decides it (`Answer`): an approval's to the
    /// approvers, which hold the inquiry - whether the person may approve its calls they tell as
    /// they count the answer, from the agent the inquiry they hold names, and an answer they do not
    /// count they refuse (`EventRefused`) -; answers to questions to the agent that asked alone,
    /// which takes only one of those asked. Who answered is the envelope's sender.
    InquiryAnswered {
        id: InquiryId,
        answer: Answer,
    },
    /// The approver's decision on an approval, to the users and the agent that asked.
    InquiryDecided {
        verdict: ApprovalVerdict,
        status: ApprovalStatus,
    },
    /// The agent no longer waits for the decision on its approval `id`: the turn that made the call
    /// ended first (issue 148). Sent to the approvers, which take it only from the agent that
    /// asked, forget the approval and close it for the users.
    InquiryWithdrawn {
        id: InquiryId,
    },
    /// Who decides the inquiry `id` ends it for those it was shown to (`shown_to`, or every user),
    /// so that their frontends no longer offer to answer: the agent its questions, answered or
    /// declined or its turn ended; an approver an approval withdrawn.
    InquiryClosed {
        id: InquiryId,
        shown_to: Option<Vec<ActorId>>,
    },
    /// Asks its receiver to respond to the event whose context it carries (issue 45), for `reason`
    /// (issue 439): built by the channel for each its moderator asks, a user as an agent (issue
    /// 649), and recorded in the system's name to them (issue 417).
    ResponseRequested {
        reason: RequestReason,
    },
    /// An answer begins: the turn `turn_id` of the sender (issue 235) - an
    /// agent's turn or an external agent's work - whose messages carry the
    /// same id. Announced before anything of it, so that an answer that is
    /// not streamed is known as under way, and which turn it is, before it
    /// ends.
    ResponseStarted {
        turn_id: TurnId,
    },
    /// The sender now stands at this state (issue 243): announced by an
    /// agent as it changes, so that the users see who works, sleeps or
    /// waits for an approval. Sent in the agent's own context, not a
    /// turn's: the state is the agent's, not part of an answer.
    StateChanged(ActorState),
    /// A piece of a message as it is written, streamed (issue 626): the next pieces of the same
    /// message are taken into it on their way (`Envelope::absorb`). Neither recorded nor heard.
    PartialMessageGenerated(Message),
    /// A message said, whole: what the channel keeps and its hearers hear. An internal one
    /// (`Message::internal`) is a step of a plan - produced while deliberating or carrying out an
    /// approved plan, carrying tool calls or proposing a plan -, never the final answer: kept in
    /// the transcript and the history like every message (issues 258, 260), but heard by no other
    /// participant and no part of the answer.
    CompleteMessageGenerated(Message),
    /// The turn `turn_id` ended and was taken over, with its answer, `messages` - those that are
    /// not internal (issue 258). The channel records the turn's end from it, and the moderator
    /// decides from it whom to ask to respond; the messages themselves were said before, each as a
    /// `CompleteMessageGenerated`, which is what the channel keeps and the agents hear. A message
    /// said outside of any turn - a user's, one an external agent says unasked - is answered by
    /// itself: it has no turn to end.
    ///
    /// If `deferred`, its answer is deferred (issue 591): its work goes on beyond it - an external
    /// agent's request whose remote task outlived it -, and its sender ends the turn again later,
    /// on its own and with the same `turn_id`: with a `TurnFinished` and the answer, or with a
    /// `TurnGivenUp` if the work fails or is given up. The turn has ended all the same: its sender
    /// takes the next request.
    TurnFinished {
        turn_id: TurnId,
        messages: Vec<Message>,
        #[serde(default, skip_serializing_if = "Not::not")]
        deferred: bool,
    },
    WakeupRequested,
    /// A plan step of the turn `turn_id` has just begun execution. Emitted
    /// directly by `AgentActor` whenever it pushes that step's instruction,
    /// so observers (e.g. the web UI) can show which step of the plan is in
    /// progress; the channel records it in its history (issue 263).
    PlanStepStarted {
        turn_id: TurnId,
        step_index: usize,
        total_steps: usize,
        description: String,
    },
    /// The plan step that was in progress has converged. Emitted directly by
    /// `AgentActor` right before it advances to the next step (or to
    /// finalization).
    PlanStepFinished {
        turn_id: TurnId,
        step_index: usize,
        total_steps: usize,
        description: String,
    },
    /// The agent's turn `turn_id` was given up for `reason` (issues 145,
    /// 258): it failed - an unreachable LLM backend, a failing component -,
    /// the channel was lowered below it, or its answer was asked for again.
    /// The agent is idle again and takes the next request. The message of
    /// a failure is meant for users: it names what failed (a component, an
    /// endpoint) but carries no file paths or secret values; the full error
    /// is in the log under the envelope's `span_id`. A stopped agent sends
    /// none: it has left the channel.
    ///
    /// Shown to users; not heard by the agents.
    TurnGivenUp {
        turn_id: TurnId,
        reason: GivenUpReason,
    },
    /// A user asks the agent `agent` to carry out the command `command`
    /// with `args` (issue 269): sent by the user's actor, which checked that
    /// the issuer may, and routed to `agent` alone, which checks again and
    /// carries it out in a turn of its own. The envelope's sender is the
    /// issuer, its security context theirs. It wakes nobody: an agent
    /// carries a command out asleep, and a quiet channel delivers it.
    CommandRequested {
        command: String,
        args: String,
        agent: ActorId,
    },
    /// A participant - a user, or an agent as well (issue 649) - asks `participant` - an agent, a
    /// user, any actor of the channel - to respond to the conversation as it stands (issue 278),
    /// without saying anything: sent by the asker's actor, which the moderator turns into the
    /// `ResponseRequested` to `participant` alone - only the moderator asks for a response, and of
    /// an asker with turns of its own counts a hop of the chain between agents. The envelope's
    /// sender is the asker, its security context theirs, so an agent's turn acts with their
    /// authority, as after a message of theirs; a user is shown the request. A person's is
    /// deliberate, as a `/wakeup` is: its thread ends being quiet (issue 557), and an agent is
    /// woken as anyone the moderator asks is. Never written to the history, never shown itself:
    /// what remains of it is the answer.
    NudgeRequested {
        participant: ActorId,
    },
    /// A command was carried out (issues 28, 269): `command` is its name
    /// without the slash, `args` what it was given, `output` what it
    /// answered. One of the session - `/agent wakeup` - the envelope's sender is
    /// the user who ran it, sent only when the answer concerns everybody (`to` is `None`, and so
    /// is `turn_id`). One an agent carried out in a turn of its own, the sender the agent,
    /// `turn_id` that turn and `to` its issuer alone if the answer was theirs, is a record of old
    /// read back from a history: an agent carries out what a person asks of it as a call (issue
    /// 645), and sends none.
    ///
    /// Shown to users, never heard by agents. Recorded by the channel with its output, to whom it
    /// went (issue 417).
    CommandExecuted {
        command: String,
        args: String,
        output: String,
        to: Option<ActorId>,
        turn_id: Option<TurnId>,
    },
    /// An agent did not carry out the command `command` (issue 269): `reason` worded for the
    /// issuer, `to`, and `turn_id` the turn it had begun in, if any. A record of old read back from
    /// a history (issue 417), shown to the issuer alone: an agent carries out what a person asks of
    /// it as a call (issue 645), and sends none.
    CommandFailed {
        command: String,
        reason: String,
        to: ActorId,
        turn_id: Option<TurnId>,
    },
    /// The agent began `activity` of its own accord in its turn `turn_id`
    /// (issue 284) - something besides answering, which nobody asked for,
    /// as against a command: "compacting its context". Worded for users, as
    /// a command answers; its end is `ActivityFinished` with the same
    /// `turn_id`, or the turn's being given up (`TurnGivenUp`). Shown to
    /// users, never heard by agents, never written to a history.
    ActivityStarted {
        turn_id: TurnId,
        activity: String,
    },
    /// The agent's `activity` in its turn `turn_id` ended (issue 284), and `output` says what came
    /// of it, worded for users. Shown to users, never heard by agents; the channel records it in
    /// its history, so that it is shown where it happened.
    ActivityFinished {
        turn_id: TurnId,
        activity: String,
        output: String,
    },
    /// `participant`, called `name`, joined the channel (issue 408). The envelope's sender is who
    /// added it - the participant itself if it joined by itself, the kernel, `ActorId::System`, if
    /// an agent was restored. Sent by the channel alone, as the participant's actor starts, so that
    /// it is the first thing the newcomer hears.
    ///
    /// The channel records it in its history, and everybody is told - the agents too, which take
    /// note of it without responding -, also whose name it is told in.
    ///
    /// `into_channel` tells a join into the channel - the participant's actor starting, told in
    /// the thread it joined in - from one into another thread of it, which it is drawn into
    /// (issue 602), and from the joins told in the other threads a newcomer takes part in: what
    /// the approver follows the participants by, asking a newcomer what waits (issue 603).
    ParticipantJoined {
        participant: ActorId,
        name: String,
        into_channel: bool,
    },
    /// `participant`, called `name`, left the channel (issues 162, 408). The envelope's sender is
    /// who removed it - the kernel itself, `ActorId::System`, if nobody did. Sent by the channel
    /// alone, once the participant's actor no longer runs in it: nothing of the participant
    /// follows, so whatever of it was under way - a turn, a call of a tool - has ended.
    ///
    /// Recorded and told as `ParticipantJoined` is. The channel delivered
    /// nothing to it from the position `until` on (issue 417): where it
    /// stopped, which its history records, so that it says to the position
    /// whom the channel delivered what.
    ///
    /// `out_of_channel` tells a leave of the channel - the participant's actor ended, told where it
    /// counts as joined, the line if it takes part there - from one of a single thread it is let
    /// go from (issue 602), and from
    /// the leaves told in its other threads: what the approver follows the channel's participants
    /// by (issue 603).
    ParticipantLeft {
        participant: ActorId,
        name: String,
        until: Position,
        out_of_channel: bool,
    },
    /// `participant` is given the channel's history from the position `from` on as it joins (issues
    /// 46, 417): how much of it `by`, called `by_name`, who added it, granted. Sent by the channel
    /// alone, in the system's name, right before `ParticipantJoined`, to the newcomer alone, and
    /// only if it shares something; recorded in its history, so that what the newcomer was
    /// delivered as it joined is read from there. Its actor has taken that part in already as it
    /// was started (`Actor::catch_up`).
    HistoryShared {
        participant: ActorId,
        from: Position,
        by: ActorId,
        by_name: String,
    },
    /// The thread `thread` was opened at `origin` (issue 557). The envelope's sender is who opened
    /// it. Sent by the channel alone, before anyone founding it joins it, and in no thread but the
    /// whole channel's: recorded in its history and told to its users, whose frontends sort what
    /// happens by thread; an agent takes no note of it.
    ThreadOpened {
        thread: ThreadId,
        origin: ThreadOrigin,
    },
    /// The thread `thread` was closed (issue 557): nothing more is said in it. The envelope's
    /// sender is who closed it. Sent, recorded and told as `ThreadOpened` is.
    ThreadClosed {
        thread: ThreadId,
    },
    /// The thread `thread` was delegated to `recipient`, called `recipient_name` (issues 558,
    /// 621): it is the sub-agent's thread from here on. The envelope's sender is the giver. Sent,
    /// recorded and told as `ThreadOpened` is, once for each thread, as its first brief is taken:
    /// to whom a thread is delegated does not change.
    ThreadDelegated {
        thread: ThreadId,
        recipient: ActorId,
        recipient_name: String,
    },
    /// A chain between agents reached its limit (issue 200): the response whose last message heard
    /// is `message` was delivered, but it made no agent respond, since that would have been more
    /// than `max_agent_hops` hops since the last user's message. `not_asked` are the agents it
    /// mentioned, empty if it mentioned none. Sent by the moderator in the name of
    /// `ActorId::System`, to those that take in the whole channel and to the agents involved: the
    /// sender of the response and those it mentioned.
    ///
    /// Recorded by the channel to whom it was told (issue 417); an agent takes no note of it.
    ChainCutOff {
        message: MessageId,
        max_agent_hops: u32,
        not_asked: Vec<ActorId>,
    },
    /// The responder policy could not choose who responds to the response whose last message heard
    /// is `message` (issue 441), and no agent was asked: the response was delivered, but no agent
    /// answers it unless one is mentioned. Sent by the moderator in the name of `ActorId::System`,
    /// to those that take in the whole channel.
    ///
    /// Recorded by the channel to whom it was told; an agent takes no note of it.
    ResponderUndecided {
        message: MessageId,
    },
    /// `message` mentioned `mentioned` by name, whom its thread did not draw in (issue 602): they
    /// take no part there once the channel drew in whom it does. Sent by the moderator in the name
    /// of `ActorId::System`, to whoever said it.
    ///
    /// Recorded by the channel to whom it was told; an agent takes no note of it.
    NotDrawnIn {
        message: MessageId,
        mentioned: Vec<ActorId>,
    },
    /// The channel is classified `channel` from now on, and every message said so far fits into it
    /// (`Classification::fitted_into`, issue 133): lowered, it releases what was said, raised, it
    /// changes nothing already said. Sent by the channel alone, in the system's name, in its line
    /// once its classification changed (issue 650), and recorded in its history (`Fitted`), so
    /// that a message is read as it stands there; told to every participant, which an agent takes
    /// no note of - what it knows it carries into what it writes next.
    ChannelFitted {
        channel: Classification,
    },
    /// The message `0.id` reads as `0` from now on (issue 234): sent by its
    /// author alone, with the id, sender and role of the message it
    /// modifies and the time it was modified as its `timestamp`. The channel
    /// admits it only for a message of its history that its sender wrote
    /// and that was not taken back, records it in its history, and every
    /// participant that holds the message records it too
    /// (`Message::modify`). It asks nobody to respond.
    MessageModified(Message),
    /// The message `message` was taken back by its author at `at` (issue
    /// 234), sent and admitted as `MessageModified`: recorded wherever the
    /// message is held (`Message::revoke`), never removed. It asks nobody to
    /// respond.
    MessageRevoked {
        message: MessageId,
        at: DateTime<Utc>,
    },
    /// The message `message` is classified `classification` from now on
    /// (issues 133, 239): sent by its author or the channel's owner, without
    /// content. The channel admits it only for a message of its history,
    /// not taken back, that its sender may reclassify so - never above the
    /// channel - and it is recorded wherever the message is held
    /// (`Message::reclassify`). It asks nobody to respond.
    MessageReclassified {
        message: MessageId,
        classification: Classification,
    },
    /// `author`, an agent, is asked to answer again instead of `target`
    /// (issues 234, 235): sent by a user's actor and routed to `author`
    /// alone. A message is admitted by the channel only if it is one of its
    /// history that `author` said, and whether the agent can is its own to
    /// decide, by its own transcript. A turn is asked of the answer under
    /// way: the channel ends that turn before it delivers the request - if
    /// it is still the one under way, else it drops the request - and the
    /// agent answers anew. It answers `RetryAccepted` or `RetryRefused`. A person's ends the quiet
    /// of the thread it is made in, as a person's nudge does (issues 567, 649).
    RetryRequested {
        target: RetryTarget,
        author: ActorId,
    },
    /// The agent answers again instead of `target` (issues 234, 235): it takes back what it
    /// replaces (`MessageRevoked`) - nothing of a turn that was under way, which it gave up - and
    /// answers in a turn of its own. Shown to users, and recorded (issue 417).
    RetryAccepted {
        target: RetryTarget,
    },
    /// The agent does not answer again instead of `target`, for `reason` (issue 234) - one of a
    /// known few, which a user interface words itself. Shown to users, and recorded (issue 417).
    RetryRefused {
        target: RetryTarget,
        reason: RetryRefused,
    },
    /// The agent was given `message` to read (issues 22, 417) - a skill
    /// loaded for it, what a compaction gave again -, as its transcript
    /// records it: sent by the agent alone, so that its channel's history
    /// holds what it read where it read it. The message is the agent's
    /// record, not one it said - its sender is whoever gave it -, so it is
    /// no message the event carries (`messages`). Delivered to nobody.
    MessageGiven {
        message: Message,
    },
    /// The delegate of a thread gives `recipient` `message` to read and asks it to respond (issue
    /// 557): the message's sender is whoever gives it, a participant of the channel, not the
    /// delegate that sends the event; given, not said, it is no message the event carries
    /// (`messages`). Recorded to the recipient by name and published to the users; no other agent
    /// hears it. The moderator asks the recipient alone to respond, as for a nudge
    /// (`RequestReason::Given`), and the recipient takes it in as given to it (`MessageGiven`).
    GivenToRead {
        recipient: ActorId,
        message: Message,
        /// What it tells of a brief, where it is given back where the thread was opened (issue
        /// 690): the brief it is of and what came of it; `None` for a brief given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        back: Option<GivenBack>,
    },
    /// The agent no longer has `message` to read, given to it before
    /// (`MessageGiven`), from `at` on (issue 537) - a prompt part that no
    /// longer holds -, as its transcript records it: sent by the agent
    /// alone, so that its channel's history holds where it stopped reading
    /// it. Delivered to nobody.
    MessageWithdrawn {
        message: MessageId,
        at: DateTime<Utc>,
    },
    /// The agent replaced its context `from` by `to` in its turn `turn_id`
    /// (issues 16, 417): what its transcript records, told to its channel's
    /// history; what replaced the older messages follows as what it was
    /// given (`MessageGiven`). Delivered to nobody - the users are told what
    /// came of it (`ActivityFinished`).
    ContextCompacted {
        turn_id: TurnId,
        from: Digest,
        to: Digest,
    },
    /// The channel did not let in an event of the receiver's own (issue 304): `rejected` names its
    /// kind (`ActorEvent::kind`), `message` the message it was or was about, if any, and `reason`
    /// is one of a known few, which a user interface words itself - the channel's one decision of
    /// what enters it, made in order as it takes the event in. Sent by the channel to the event's
    /// sender alone, and recorded to it alone (issue 417); what was rejected entered nothing.
    EventRejected {
        rejected: String,
        message: Option<MessageId>,
        reason: Rejection,
    },
    /// The actor an event of `to`'s went to does not take it (issue 567): `refused` names its kind,
    /// `message` the message it was or was about, if any, and `reason` is one of the known few, as
    /// for `EventRejected` - which tells what the channel did not let in, this what an actor did
    /// not take. Sent by that actor to `to` alone, and recorded to it alone; what was refused
    /// changed nothing there.
    EventRefused {
        to: ActorId,
        refused: String,
        message: Option<MessageId>,
        reason: Rejection,
    },
}

/// Why a moderator asks an actor to respond (issue 439). Ordered by how much
/// the answer is wanted: an agent that takes several requests into one turn
/// answers for the strongest reason among them. The default is the weakest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestReason {
    /// Its `ResponderPolicy` chose it: nobody mentioned it, and whether it
    /// has anything to add is the policy's guess.
    #[default]
    Chosen,
    /// Its `ResponderPolicy` could not choose, and the moderator asks every agent the policy could
    /// have chosen, so that what was said is not left unanswered (issue 441).
    Undecided,
    /// A user or an agent nudged it to go on (issues 278, 649).
    Nudged,
    /// What it responds to mentions it, by its handle or with `@all` - an agent or a user alike
    /// (issue 649).
    Mentioned,
    /// It was given something to read (`GivenToRead`, issue 557): the strongest reason, since a
    /// delegate asks it for what came of a brief, and waits for nothing else.
    Given,
}

/// Who may send an event into a channel (`ActorEvent::sent_by`, issue 658): what the channel's
/// door asks of its sender before anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentBy {
    /// Any actor taking part: what is said and changes of it, requests to answer again, what an
    /// actor did not take - and every kind not named for another (`ActorEvent::sent_by` names
    /// each).
    Anyone,
    /// A person: an operation asked of an agent, an answer to an inquiry, what a command of the
    /// session they carried out said to everyone.
    User,
    /// An actor that answers in turns of its own: the steps and the end of its turn, what it was
    /// given, a compaction of its context. Whether it does is the actor's to tell
    /// (`Actor::turns`), not its id's: the channel hands it to `admits`.
    Turns,
    /// The channel's approver: what came of an approval.
    Approver,
    /// A thread's delegate: what it gives to read.
    Delegate,
    /// No actor: the channel's own word - its announcements of a change of who takes part or of a
    /// thread, what it makes of a routing (its notices, its requests to respond) and its
    /// rejections. What it tells in someone's name reaches them too: nothing of theirs is echoed
    /// back to them.
    Channel,
    /// Nobody any more: a record of old, read back from the history as it was sent then - what an
    /// agent told of a command it carried out (issue 645). Admitted from no actor, and delivered as
    /// any event its sender sent, not echoed back to them.
    Nobody,
}

impl SentBy {
    /// Whether an event of this rule may come from `sender`, which answers in turns of its own if
    /// `answers`.
    pub fn admits(self, sender: ActorId, answers: bool) -> bool {
        match self {
            SentBy::Anyone => true,
            SentBy::User => sender.as_user_id().is_some(),
            SentBy::Turns => answers,
            SentBy::Approver => matches!(sender, ActorId::Approver(_)),
            SentBy::Delegate => matches!(sender, ActorId::Delegate(_)),
            SentBy::Channel | SentBy::Nobody => false,
        }
    }
}

/// What a request to answer again is about (issue 235).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryTarget {
    /// A message the agent said, in the channel's history (issue 234).
    Message(MessageId),
    /// The answer the agent gives in this turn, still under way.
    Turn(TurnId),
}

impl fmt::Display for RetryTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RetryTarget::Message(message) => write!(f, "message {message}"),
            RetryTarget::Turn(turn) => write!(f, "turn {turn}"),
        }
    }
}

impl ActorEvent {
    /// The event as `reader` is given it, who sees as far as `visibility` (issues 54, 133, 630,
    /// 645, 651): every message it says - streaming, complete, or among the answer of a turn that
    /// finished -, changes or gives to read as they are given it (`Message::as_seen_by`), `None`
    /// if nothing of a single one is left; nothing of the agent's record of what it read and did
    /// to its context, which is its sender's alone; any other event as it is. Asks are left as
    /// they are: the approvers see the arguments of a call they are asked to decide.
    pub(crate) fn as_seen_by(&self, reader: ActorId, visibility: Visibility) -> Option<ActorEvent> {
        let seen = |message: &Message| message.as_seen_by(reader, visibility);
        match self {
            ActorEvent::PartialMessageGenerated(m) => {
                seen(m).map(ActorEvent::PartialMessageGenerated)
            }
            ActorEvent::CompleteMessageGenerated(m) => {
                seen(m).map(ActorEvent::CompleteMessageGenerated)
            }
            ActorEvent::MessageModified(m) => seen(m).map(ActorEvent::MessageModified),
            ActorEvent::TurnFinished { turn_id, messages, deferred } => {
                Some(ActorEvent::TurnFinished {
                    turn_id: *turn_id,
                    messages: messages.iter().filter_map(seen).collect(),
                    deferred: *deferred,
                })
            }
            ActorEvent::GivenToRead { recipient, message, back } => seen(message).map(|message| {
                ActorEvent::GivenToRead { recipient: *recipient, message, back: *back }
            }),
            ActorEvent::MessageGiven { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. } => None,
            other => Some(other.clone()),
        }
    }

    /// The event as it leaves its sender for the channel (issues 54, 133): as everybody is given
    /// it, who sees as far as the channel and invoked none of its calls (`as_seen_by`). `None` if
    /// nothing of it is left to show.
    pub fn published(&self) -> Option<ActorEvent> {
        self.as_seen_by(ActorId::None, Visibility::Channel)
    }

    /// How far anything of it is seen (issue 651): `Channel` if anything of it is published,
    /// `Owner` if anything is given whoever may read its sender's context alone, `None` if nothing
    /// is given anybody but its sender - or the person whose call it carries (`invoked_by`), which
    /// a store keeps beside it. What a store keeps of what it recorded, and filters by.
    pub(crate) fn visibility(&self) -> Option<Visibility> {
        let shown = |visibility: &Visibility| self.as_seen_by(ActorId::None, *visibility).is_some();
        [Visibility::Channel, Visibility::Owner].into_iter().find(shown)
    }

    /// Whether anybody but its sender is given anything of it (issue 651): something published,
    /// something whoever may read its sender's context sees (`visibility`), or the call of the
    /// person it carries (`invoked_by`). What the channel records where nothing of it is published:
    /// to whom the rule sends it, so that a read of the history finds it, or to nobody.
    pub fn is_seen_by_others(&self) -> bool {
        self.visibility().is_some() || self.invoked_by().is_some()
    }

    /// The event as a channel's history records it (issues 223, 417): a message said, a step of a
    /// plan included (issue 258); how a turn ended - without its answer, which the history holds
    /// as the messages said before it (`HistoryStore::answer`, issue 261); where a step of its plan
    /// began (issue 263); a command carried out, with its answer, or not (issue 269); what came of
    /// what an agent did of its own accord (issue 284); who joined or left (issue 408); a change of
    /// a message (issue 234), and the channel's classification its messages are fitted into (issue
    /// 650); what an agent was given, where it stopped reading a part given (issue 537), and a
    /// compaction of its context; the answer to a request to answer again, a chain cut off, a
    /// rejection, a refusal and a request to respond (issue 417); what an actor's state depends on
    /// receiving, to be delivered again from the history (issue 223) - a command and a request to
    /// answer again asked of an agent, approvals, questions asked and closed. `None` for what the
    /// history does not record: what streams, a beginning whose end is recorded, where an actor
    /// stands, a nudge - recorded as the request it becomes -, and the answers to questions, which
    /// go to the tool alone (issue 165).
    pub(crate) fn as_recorded(&self) -> Option<ActorEvent> {
        match self {
            ActorEvent::TurnFinished { turn_id, deferred, .. } => Some(ActorEvent::TurnFinished {
                turn_id: *turn_id,
                messages: Vec::new(),
                deferred: *deferred,
            }),
            // The answers to questions go to the tool alone, never into a history (issue 165).
            ActorEvent::InquiryAnswered {
                answer: Answer::Responses { .. } | Answer::Declined { .. },
                ..
            }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ActivityStarted { .. } => None,
            ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandRequested { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::ChannelFitted { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. } => Some(self.clone()),
        }
    }

    /// Whether a call waits for it (issue 557): an inquiry, from its putting to its end - what a
    /// frontend shows of a thread other than the one it shows (`Envelope::is_shown_in_line`).
    pub fn is_waited_for(&self) -> bool {
        match self {
            ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. } => true,
            ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::StateChanged(_)
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::WakeupRequested
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandRequested { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::ChannelFitted { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. } => false,
        }
    }

    /// Whether it may be lost on its way to an actor whose inbox has no
    /// room (issue 223): what streams, where an actor stands, the start of
    /// what ends with an event the history records, and what only asks to
    /// be woken or asks for a response, which the channel records as the
    /// request it becomes. What the history records is delivered from there
    /// instead; the answers to questions, which it never records (issue
    /// 165), are not lost.
    pub fn is_transient(&self) -> bool {
        match self {
            ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::StateChanged(_)
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::WakeupRequested
            | ActorEvent::NudgeRequested { .. } => true,
            ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandRequested { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::ChannelFitted { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. } => false,
        }
    }

    /// The message the event is or is about, if any: a message said, or one it changes, takes back,
    /// reclassifies, asks to be answered again or gives to read - what a rejection of it names
    /// (`EventRejected`).
    pub fn subject_message(&self) -> Option<MessageId> {
        match self {
            ActorEvent::PartialMessageGenerated(m)
            | ActorEvent::CompleteMessageGenerated(m)
            | ActorEvent::MessageModified(m) => Some(m.id),
            ActorEvent::MessageRevoked { message, .. }
            | ActorEvent::MessageReclassified { message, .. } => Some(*message),
            ActorEvent::RetryRequested { target: RetryTarget::Message(message), .. } => {
                Some(*message)
            }
            ActorEvent::GivenToRead { message, .. } => Some(message.id),
            _ => None,
        }
    }

    /// The messages the event carries, in order; none for an event that
    /// carries no message.
    pub fn messages(&self) -> Vec<&Message> {
        match self {
            ActorEvent::PartialMessageGenerated(m)
            | ActorEvent::CompleteMessageGenerated(m)
            | ActorEvent::MessageModified(m) => vec![m],
            ActorEvent::TurnFinished { messages, .. } => messages.iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Who may send it into a channel (issue 658): what the channel's door asks of its sender
    /// before anything else.
    pub fn sent_by(&self) -> SentBy {
        match self {
            // Who joined or left (issue 408), what a newcomer was given of the history (issue
            // 417), a thread opened, closed (issue 557) or delegated (issue 621).
            ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            // What the channel tells of a routing, in the system's name (issues 200, 441, 602): its
            // notices, and whom it asks to respond (issue 258).
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::ResponseRequested { .. }
            // A classification of the channel its messages are fitted into (issue 650).
            | ActorEvent::ChannelFitted { .. }
            // Why it did not let something in, to its sender alone (issue 304).
            | ActorEvent::EventRejected { .. } => SentBy::Channel,
            // What an agent told of a command it carried out, to its issuer or to everyone: a
            // record of old read back from the history, which no actor sends any more (issue 645).
            ActorEvent::CommandFailed { .. }
            | ActorEvent::CommandExecuted { turn_id: Some(_), .. }
            | ActorEvent::CommandExecuted { to: Some(_), .. } => SentBy::Nobody,
            // What the channel records of a turn besides its messages, the start of an activity
            // and the end of a step of its plan (issue 284): of one that has turns; what an agent
            // was given to read and a compaction of its context (issue 417).
            ActorEvent::PlanStepStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::MessageGiven { .. } => SentBy::Turns,
            // An operation asked of an agent (issues 269, 645), an answer to an inquiry (issues
            // 165, 419) - put to persons alone (issue 649) -, what a command of the session said to
            // everyone, by the person who carried it out.
            ActorEvent::CommandRequested { .. }
            | ActorEvent::CommandExecuted { turn_id: None, to: None, .. }
            | ActorEvent::InquiryAnswered { .. } => SentBy::User,
            ActorEvent::InquiryDecided { .. } => SentBy::Approver,
            // Something given to read by a thread's delegate (issue 557).
            ActorEvent::GivenToRead { .. } => SentBy::Delegate,
            // Every kind named here, each decided for: a new kind decides too.
            ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            // A nudge (issue 278), of a person and an agent alike (issue 649).
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::EventRefused { .. } => SentBy::Anyone,
        }
    }

    /// Whether, recorded (`as_recorded`), it is an item of its history - a message said or
    /// given, where an agent stopped reading one given, the start of a plan's step, a command
    /// carried out or not, an activity ended, a compaction, a turn's end, a change of who takes
    /// part or of the threads, a notice, a request - rather than a change of what was said before:
    /// what a reader of the history is given as it stands (`StandingItems`), a change being in the
    /// message it changes. What is recorded only to be delivered again (issue 223) - a command or a
    /// request to answer again asked of an agent, approvals and questions - is neither: never in a
    /// page, shown live alone; and so is what the history does not record.
    pub fn is_item(&self) -> bool {
        match self {
            ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::ContextCompacted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::ResponseRequested { .. } => true,
            ActorEvent::MessageReclassified { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::ChannelFitted { .. } => false,
            // Recorded to be delivered, not read (issue 223): neither an item nor a change.
            ActorEvent::CommandRequested { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. } => false,
            // Not recorded.
            ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ActivityStarted { .. } => false,
        }
    }

    /// Whether it happens in one thread of its channel (issue 557) - the one its context names -
    /// rather than in the whole channel: a classification of the channel, a change of a message,
    /// which reaches whoever holds the message, on every branch of a transcript too, and a thread
    /// opened, closed or delegated happen in the whole channel, everything else in its thread.
    pub fn is_of_thread(&self) -> bool {
        match self {
            ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::ChannelFitted { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. } => false,
            ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::CommandRequested { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::HistoryShared { .. }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ActivityStarted { .. } => true,
        }
    }

    /// Whether, recorded, it is part of the conversation - something said, given or done in it, a
    /// change of it, a turn's end, a change of who takes part -, rather than what was only told or
    /// asked about it: a notice, a request to respond, what a newcomer was given. What "the last
    /// thing" in a channel is read among (issue 417). Nothing the history does not record is.
    pub fn is_conversation(&self) -> bool {
        match self {
            ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::GivenToRead { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandExecuted { .. }
            | ActorEvent::ContextCompacted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::ParticipantJoined { .. }
            | ActorEvent::ParticipantLeft { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::ChannelFitted { .. } => true,
            ActorEvent::HistoryShared { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::EventRefused { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CommandRequested { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryClosed { .. }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ActivityStarted { .. } => false,
        }
    }

    /// The message, if this is one said, whole.
    pub fn said(&self) -> Option<&Message> {
        match self {
            ActorEvent::CompleteMessageGenerated(message) => Some(message),
            _ => None,
        }
    }

    /// The message it modifies, takes back or reclassifies, if it does.
    pub fn changed(&self) -> Option<MessageId> {
        match self {
            ActorEvent::MessageModified(message) => Some(message.id),
            ActorEvent::MessageRevoked { message, .. }
            | ActorEvent::MessageReclassified { message, .. } => Some(*message),
            _ => None,
        }
    }

    /// Applies what it changes to `standing`, a message said before it as it stands, and says
    /// whether that changed it: a modification, a revocation or a reclassification of that message
    /// (`Message::modify`, `revoke`, `reclassify`), and a fitting of the channel's, which applies
    /// to every message before it (`Message::fit_into`). Every other event changes nothing. The one
    /// rule by which what stands is read from a history.
    pub fn fold_into(&self, standing: &mut Message) -> bool {
        match self {
            ActorEvent::MessageModified(message) if message.id == standing.id => {
                standing.modify(message)
            }
            ActorEvent::MessageRevoked { message, at } if *message == standing.id => {
                standing.revoke(*at)
            }
            ActorEvent::MessageReclassified { message, classification }
                if *message == standing.id =>
            {
                standing.reclassify(classification)
            }
            ActorEvent::ChannelFitted { channel } => standing.fit_into(channel),
            _ => false,
        }
    }

    /// The person whose call one of the messages it carries holds (`Message::invoked_by`, issue
    /// 645) - a message said or changed (`messages`); a message given to read holds no call, as the
    /// channel's door lets it in only as text (issue 557): what a store keeps of it, and filters
    /// by; `None` for every other event.
    pub(crate) fn invoked_by(&self) -> Option<UserId> {
        self.messages().into_iter().find_map(Message::invoked_by)
    }

    /// What the message it says was produced from - the digests of the transcript before it and of
    /// the frame around it (issue 426) -, and in which turn, if it says one and both are known:
    /// whether what its author saw can be shown (issue 207).
    pub fn produced_from(&self) -> Option<(Option<Digest>, Digest, TurnId)> {
        let said = self.said()?;
        let (transcript, frame) = said.produced_from()?;
        Some((transcript, frame, said.turn_id?))
    }

    /// Why a request to respond asks (issue 439); `None` for every other
    /// event.
    pub fn request_reason(&self) -> Option<RequestReason> {
        match self {
            ActorEvent::ResponseRequested { reason } => Some(*reason),
            _ => None,
        }
    }

    /// The variant's name, for logs - never the payload, which may carry
    /// message content.
    pub fn kind(&self) -> &'static str {
        match self {
            ActorEvent::InquiryPut { .. } => "InquiryPut",
            ActorEvent::InquiryAnswered { .. } => "InquiryAnswered",
            ActorEvent::InquiryDecided { .. } => "InquiryDecided",
            ActorEvent::InquiryWithdrawn { .. } => "InquiryWithdrawn",
            ActorEvent::InquiryClosed { .. } => "InquiryClosed",
            ActorEvent::ResponseRequested { .. } => "ResponseRequested",
            ActorEvent::ResponseStarted { .. } => "ResponseStarted",
            ActorEvent::StateChanged(_) => "StateChanged",
            ActorEvent::PartialMessageGenerated(_) => "PartialMessageGenerated",
            ActorEvent::CompleteMessageGenerated(_) => "CompleteMessageGenerated",
            ActorEvent::TurnFinished { .. } => "TurnFinished",
            ActorEvent::WakeupRequested => "WakeupRequested",
            ActorEvent::PlanStepStarted { .. } => "PlanStepStarted",
            ActorEvent::PlanStepFinished { .. } => "PlanStepFinished",
            ActorEvent::TurnGivenUp { .. } => "TurnGivenUp",
            ActorEvent::CommandRequested { .. } => "CommandRequested",
            ActorEvent::NudgeRequested { .. } => "NudgeRequested",
            ActorEvent::CommandExecuted { .. } => "CommandExecuted",
            ActorEvent::CommandFailed { .. } => "CommandFailed",
            ActorEvent::ActivityStarted { .. } => "ActivityStarted",
            ActorEvent::ActivityFinished { .. } => "ActivityFinished",
            ActorEvent::ParticipantJoined { .. } => "ParticipantJoined",
            ActorEvent::ParticipantLeft { .. } => "ParticipantLeft",
            ActorEvent::HistoryShared { .. } => "HistoryShared",
            ActorEvent::ThreadOpened { .. } => "ThreadOpened",
            ActorEvent::ThreadClosed { .. } => "ThreadClosed",
            ActorEvent::ThreadDelegated { .. } => "ThreadDelegated",
            ActorEvent::ChannelFitted { .. } => "ChannelFitted",
            ActorEvent::ChainCutOff { .. } => "ChainCutOff",
            ActorEvent::ResponderUndecided { .. } => "ResponderUndecided",
            ActorEvent::NotDrawnIn { .. } => "NotDrawnIn",
            ActorEvent::MessageModified(_) => "MessageModified",
            ActorEvent::MessageRevoked { .. } => "MessageRevoked",
            ActorEvent::MessageReclassified { .. } => "MessageReclassified",
            ActorEvent::RetryRequested { .. } => "RetryRequested",
            ActorEvent::RetryAccepted { .. } => "RetryAccepted",
            ActorEvent::RetryRefused { .. } => "RetryRefused",
            ActorEvent::EventRejected { .. } => "EventRejected",
            ActorEvent::EventRefused { .. } => "EventRefused",
            ActorEvent::MessageGiven { .. } => "MessageGiven",
            ActorEvent::GivenToRead { .. } => "GivenToRead",
            ActorEvent::MessageWithdrawn { .. } => "MessageWithdrawn",
            ActorEvent::ContextCompacted { .. } => "ContextCompacted",
        }
    }
}

/// Why the channel did not let an event in (`ActorEvent::EventRejected`, issue 304), or the actor
/// it went to did not take it (`ActorEvent::EventRefused`, issue 567) - the approver an answer to
/// an approval it does not hold as `Invalid`, one of someone who may not approve as `Forbidden` -,
/// worded for its sender, as the web UI and the TUI word it after "… was not let in:" or "… was
/// not taken:".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    /// Its sender may not do this here - change another's message, ask for
    /// another answer, answer questions in this channel.
    #[error("you may not do this here")]
    Forbidden,
    /// Classified so, it may not enter the channel - above it, or with a
    /// compartment it does not admit or that is not configured.
    #[error("it is classified so that the channel does not admit it")]
    ClassificationRefused,
    /// The message it is about is not in the channel.
    #[error("the message it is about is not in the channel")]
    MessageNotFound,
    /// The message it is about was taken back, or cannot be changed so.
    #[error("the message it is about was taken back or cannot be changed so")]
    MessageUnchangeable,
    /// Sent into a thread that was closed (issue 557): nothing more is said in it.
    #[error("the thread it is sent into is closed")]
    ThreadClosed,
    /// Said in a thread whose circle is closed by one outside it (issue 602): nobody but those it
    /// was opened with says anything there.
    #[error("only those it was opened with speak in the thread it is sent into")]
    ClosedCircle,
    /// It does not fit the channel as it is: sent in another's name, about
    /// someone who takes no part, in a thread the channel does not have
    /// (issue 557), or asking what cannot be asked.
    #[error("it does not fit the channel as it is")]
    Invalid,
}

/// Why an agent does not answer again instead of one of its messages (issue
/// 234), as `ActorEvent::RetryRefused` tells it: a closed set, so that a
/// user interface can word and react to each itself. The text is for logs
/// and the TUI, after "… cannot answer again:".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum RetryRefused {
    #[error("it is not an answer of its own that it could give again")]
    NotItsAnswer,
    #[error("more was said or done since")]
    NotLast,
    #[error("calls of tools that ran would be taken back with it")]
    CallsRan,
    /// A later request, to respond or to answer again, came with it and is
    /// answered instead.
    #[error("it was asked again since")]
    AskedAgain,
    /// An external agent's remote side keeps what it was given (issue 205).
    #[error("it runs elsewhere and cannot take back what it was given")]
    Elsewhere,
    /// The answer asked for again while under way (issue 235) had ended
    /// when the request came: a cancel came first, or it failed.
    #[error("its answer had already ended")]
    Ended,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{Envelope, EventContext};
    use crate::agent::AgentId;
    use crate::message::testing::{id, make_message};
    use crate::message::MessageRole;
    use crate::tool::testing::make_tool_call;

    #[test]
    fn published_events_carry_redacted_messages() {
        use crate::operation::CallVisibility;
        use crate::tool::ToolCall;
        let hidden = Message {
            tool_calls: vec![ToolCall {
                id: None,
                arguments: serde_json::json!({}),
                visibility: CallVisibility::HIDDEN,
                ..make_tool_call("f")
            }],
            content: None,
            role: MessageRole::Assistant,
            ..make_message(MessageId::new())
        };
        let text = Message {
            content: Some("hi".to_string()),
            role: MessageRole::Assistant,
            ..make_message(MessageId::new())
        };

        assert!(
            ActorEvent::CompleteMessageGenerated(hidden.clone()).published().is_none(),
            "nothing left to show"
        );
        assert!(ActorEvent::PartialMessageGenerated(hidden.clone()).published().is_none());
        match (ActorEvent::TurnFinished {
            turn_id: TurnId::new(),
            messages: vec![hidden.clone(), text.clone()],
            deferred: false,
        })
        .published()
        {
            Some(ActorEvent::TurnFinished { messages, .. }) => {
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].id, text.id);
            }
            other => panic!("expected the response, got {other:?}"),
        }
        let ended = ActorEvent::TurnFinished {
            turn_id: TurnId::new(),
            messages: vec![hidden],
            deferred: false,
        };
        assert!(
            matches!(
                ended.published(),
                Some(ActorEvent::TurnFinished { messages: m, .. }) if m.is_empty()
            ),
            "the end of the turn is still announced"
        );
    }

    /// Issue 651: how far anything of an event is seen - what a store keeps of it: by the channel
    /// what is published, by whoever may read its sender's context alone what is nothing but the
    /// owner's reasoning or a person's hidden call, which the store keeps that person beside, and
    /// by nobody but its sender the agent's record of its context.
    #[test]
    fn an_event_is_seen_as_far_as_anything_of_it_is() {
        use crate::operation::{CallVisibility, Invoker};
        use crate::tool::ToolCall;
        let message = |content: Option<&str>, reasoning: Visibility| Message {
            content: content.map(str::to_string),
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: reasoning,
            ..make_message(MessageId::new())
        };
        let said = |message| ActorEvent::CompleteMessageGenerated(message);
        assert_eq!(
            said(message(Some("hi"), Visibility::Owner)).visibility(),
            Some(Visibility::Channel),
            "published"
        );
        assert_eq!(
            said(message(None, Visibility::Owner)).visibility(),
            Some(Visibility::Owner),
            "the owner's reasoning alone"
        );
        assert_eq!(
            ActorEvent::MessageModified(message(None, Visibility::Owner)).visibility(),
            Some(Visibility::Owner),
            "a change of it alike"
        );
        let withdrawn = ActorEvent::MessageWithdrawn { message: id(1), at: Utc::now() };
        assert_eq!(withdrawn.visibility(), None, "its sender's record alone");
        let person = UserId::new();
        let theirs = ActorEvent::CompleteMessageGenerated(Message {
            content: None,
            tool_calls: vec![ToolCall {
                visibility: CallVisibility::HIDDEN,
                invoker: Invoker::Person(person),
                ..make_tool_call("recall")
            }],
            ..make_message(MessageId::new())
        });
        assert_eq!(
            (theirs.visibility(), theirs.invoked_by()),
            (Some(Visibility::Owner), Some(person)),
            "a person's hidden call alone: the owner's, and theirs, whom the store keeps beside"
        );
    }

    /// Issue 651: what is seen by anybody but its sender - what the channel records where the rule
    /// sends it, where nothing of it is published: a change of nothing but the owner's reasoning,
    /// a hidden call of the model's or of a person's; not the agent's record of its context, nor a
    /// message with nothing in it.
    #[test]
    fn what_is_seen_by_others_is_recorded_for_them() {
        use crate::operation::{CallVisibility, Invoker};
        use crate::tool::ToolCall;
        let owners = Message {
            content: None,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            ..make_message(MessageId::new())
        };
        let hidden = |invoker| Message {
            content: None,
            tool_calls: vec![ToolCall {
                visibility: CallVisibility::HIDDEN,
                invoker,
                ..make_tool_call("recall")
            }],
            ..make_message(MessageId::new())
        };
        assert!(ActorEvent::MessageModified(owners).is_seen_by_others(), "the owner's reasoning");
        let persons = ActorEvent::MessageModified(hidden(Invoker::Person(UserId::new())));
        assert!(persons.is_seen_by_others(), "a person's hidden call");
        let models = ActorEvent::CompleteMessageGenerated(hidden(Invoker::Model));
        assert!(models.is_seen_by_others(), "a model's hidden call, by the owner's readers");
        let empty = Message { content: None, ..make_message(MessageId::new()) };
        assert!(!ActorEvent::CompleteMessageGenerated(empty).is_seen_by_others(), "nothing in it");
        let given = ActorEvent::MessageGiven { message: make_message(MessageId::new()) };
        assert!(!given.is_seen_by_others(), "the agent's record of its context");
    }

    /// Issue 658: who may send an event into a channel is the event's: the channel's own word - an
    /// announcement, a notice of a routing, a request to respond - comes from no actor, what is
    /// said and a nudge from anyone, what a command of the session said to everyone from a person,
    /// what an agent was given from one that answers in turns of its own - as it tells, whatever
    /// its id -, and what a delegate gives from a thread's delegate; a record of old from nobody
    /// any more (issue 645).
    #[test]
    fn who_may_send_an_event_into_a_channel_is_the_events() {
        use crate::user::UserId;
        let (user, agent) = (ActorId::User(UserId::new()), ActorId::Agent(AgentId::new()));
        let delegate = ActorId::Delegate(ThreadId::new());
        let said = make_message(MessageId::new());
        let declined = Answer::Declined { agent_id: AgentId::new() };
        let executed = |to: Option<ActorId>, turn_id: Option<TurnId>| ActorEvent::CommandExecuted {
            command: "agent".into(),
            args: String::new(),
            output: String::new(),
            to,
            turn_id,
        };
        let rules = [
            (ActorEvent::ThreadClosed { thread: ThreadId::new() }, SentBy::Channel),
            (executed(None, None), SentBy::User),
            (executed(Some(user), None), SentBy::Nobody),
            (executed(None, Some(TurnId::new())), SentBy::Nobody),
            (ActorEvent::ResponderUndecided { message: MessageId::new() }, SentBy::Channel),
            (ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }, SentBy::Channel),
            (ActorEvent::CompleteMessageGenerated(said.clone()), SentBy::Anyone),
            (ActorEvent::NudgeRequested { participant: agent }, SentBy::Anyone),
            (ActorEvent::InquiryAnswered { id: InquiryId::new(), answer: declined }, SentBy::User),
            (ActorEvent::MessageGiven { message: said.clone() }, SentBy::Turns),
            (
                ActorEvent::GivenToRead { recipient: agent, message: said, back: None },
                SentBy::Delegate,
            ),
        ];
        for (event, rule) in &rules {
            assert_eq!(event.sent_by(), *rule, "{}", event.kind());
        }
        // Of today's actors, the agent's alone answers in turns of its own.
        let senders = [(user, false), (agent, true), (delegate, false)];
        let admitted = |rule: SentBy| senders.map(|(sender, answers)| rule.admits(sender, answers));
        assert_eq!(admitted(SentBy::Channel), [false; 3], "by no actor");
        assert_eq!(admitted(SentBy::Nobody), [false; 3], "by no actor any more");
        assert_eq!(admitted(SentBy::Anyone), [true; 3], "by anyone");
        assert_eq!(admitted(SentBy::User), [true, false, false], "by a person");
        assert_eq!(admitted(SentBy::Turns), [false, true, false], "by one that answers in turns");
        assert_eq!(admitted(SentBy::Delegate), [false, false, true], "by a delegate");
        assert!(!SentBy::Turns.admits(agent, false), "not by its id: as it tells");
    }

    /// Issues 557, 621: a thread opened, closed or delegated is of the whole channel, an item of
    /// its history told to its users - not to its agents, which take no note of it - and recorded
    /// as it was.
    #[test]
    fn a_thread_opened_closed_or_delegated_is_the_whole_channels_and_told_to_its_users() {
        use crate::history::Recipients;
        let thread = ThreadId::new();
        let by = EventContext { sender_id: ActorId::System, ..EventContext::default() };
        let origin = ThreadOrigin { thread: ThreadId::new(), message: id(1) };
        let recipient = ActorId::Agent(AgentId::new());
        let recipient_name = "helper".to_string();
        let opened = ActorEvent::ThreadOpened { thread, origin };
        let closed = ActorEvent::ThreadClosed { thread };
        let delegated = ActorEvent::ThreadDelegated {
            thread,
            recipient,
            recipient_name: recipient_name.clone(),
        };
        for event in [opened.clone(), closed, delegated.clone()] {
            assert!(!event.is_of_thread(), "of the whole channel: {event:?}");
            assert!(event.is_item(), "an item: {event:?}");
            assert_eq!(
                Envelope::new(by.clone(), event.clone()).recipients(),
                Recipients::participants(false),
                "the users: {event:?}"
            );
        }
        assert!(
            matches!(
                opened.as_recorded(),
                Some(ActorEvent::ThreadOpened { thread: t, origin: o })
                    if t == thread && o == origin
            ),
            "recorded as it was"
        );
        assert!(
            matches!(
                delegated.as_recorded(),
                Some(ActorEvent::ThreadDelegated { thread: t, recipient: r, recipient_name: n })
                    if t == thread && r == recipient && n == recipient_name
            ),
            "recorded as it was"
        );
    }

    /// Issue 557: what a delegate gives to read happens in its thread, an item of its history, and
    /// goes to its recipient by name and to the users - no other agent hears it -, and is recorded
    /// as it was.
    #[test]
    fn something_given_to_read_goes_to_its_recipient_and_the_users() {
        use crate::history::Takes;
        use std::collections::BTreeSet;
        let thread = ThreadId::new();
        let recipient = ActorId::Agent(AgentId::new());
        let message = make_message(id(1));
        let given = ActorEvent::GivenToRead { recipient, message: message.clone(), back: None };
        assert!(given.is_of_thread(), "of its thread");
        let written = serde_json::to_value(&given).expect("written");
        assert!(written["GivenToRead"].get("back").is_none(), "a brief tells of no brief");
        assert!(given.is_item(), "an item");
        let by = EventContext {
            sender_id: ActorId::Delegate(thread),
            thread_id: thread,
            ..EventContext::default()
        };
        let recipients = Envelope::new(by, given.clone()).recipients();
        let in_thread = BTreeSet::from([thread]);
        assert!(
            recipients.goes_to(recipient, Takes::Threads, &in_thread, Some(thread)),
            "to its recipient"
        );
        let other = ActorId::Agent(AgentId::new());
        assert!(
            !recipients.goes_to(other, Takes::Threads, &in_thread, Some(thread)),
            "to no other agent"
        );
        let user = ActorId::User(UserId::new());
        assert!(recipients.goes_to(user, Takes::Channel, &in_thread, Some(thread)), "to the users");
        assert!(
            matches!(
                given.as_recorded(),
                Some(ActorEvent::GivenToRead { recipient: r, message: m, .. })
                    if r == recipient && m.id == message.id
            ),
            "recorded as it was"
        );
    }

    #[test]
    fn an_event_folds_into_the_message_it_changes_and_says_whether_it_did() {
        use crate::confidentiality::Confidentiality;
        let at = Utc::now();
        let mut message = make_message(id(1));
        assert!(
            !ActorEvent::MessageRevoked { message: id(2), at }.fold_into(&mut message),
            "another message"
        );
        assert!(
            !ActorEvent::CompleteMessageGenerated(make_message(id(1))).fold_into(&mut message),
            "says, changes nothing"
        );
        assert!(ActorEvent::MessageModified(Message {
            content: Some("changed".to_string()),
            ..make_message(id(1))
        })
        .fold_into(&mut message));
        assert_eq!(message.content.as_deref(), Some("changed"));
        let fitted =
            ActorEvent::ChannelFitted { channel: Classification::general(Confidentiality::Public) };
        assert!(fitted.fold_into(&mut message), "lowered to the channel's");
        assert!(!fitted.fold_into(&mut message), "fits already");
        assert!(ActorEvent::MessageRevoked { message: id(1), at }.fold_into(&mut message));
        assert!(
            !ActorEvent::MessageRevoked { message: id(1), at }.fold_into(&mut message),
            "taken back already"
        );
    }
}
