//! What happens in a channel as an actor sends it or is sent it (`ActorEvent`): messages and turns,
//! commands, approvals and questions - with why an actor is asked to answer (`RequestReason`), what
//! an answer asked for again is about (`RetryTarget`), and why the channel did not let an event in
//! (`Rejection`).

use super::{ActorId, ActorState};
use crate::agent::{AgentId, RetryRefused};
use crate::approval::{ApprovalDecision, ApprovalId, ApprovalRequest, ApprovalVerdict};
use crate::chain::Position;
use crate::channel::{ThreadId, ThreadOrigin};
use crate::confidentiality::Classification;
use crate::digest::Digest;
use crate::message::{Message, MessageId};
use crate::question::{QuestionId, QuestionRequest, Response};
use crate::turn::GivenUpReason;
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Not;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ActorEvent {
    /// An agent's call waits for a decision on `request` (issue 13): asked by the agent of the
    /// approvers, and by an approver of the users - of `to` alone where it names one, a user who
    /// joined while the request waited (issue 603).
    ApprovalRequested {
        request: ApprovalRequest,
        to: Option<ActorId>,
    },
    /// A user's answer to the approval request `id` (issue 567): whether they approve, and their
    /// part alone (`decision`, issue 419). Sent to the approvers, which hold the request: which
    /// agent asked, and whether the user may approve its calls, the approver tells as it counts
    /// the answer, and an answer it does not count it refuses (`EventRefused`).
    ApprovalAnswered {
        id: ApprovalId,
        approved: bool,
        decision: ApprovalDecision,
    },
    /// The approver's decision on a request, to the users and the agent that asked.
    ApprovalGranted(ApprovalVerdict),
    ApprovalDenied(ApprovalVerdict),
    ApprovalTimedOut(ApprovalVerdict),
    /// The agent no longer waits for the decision on its request `id`: the
    /// turn that made the call ended first (issue 148). Sent by the agent to
    /// the approvers, which take it only from the agent that asked, and by
    /// an approver to the users, so that nobody is asked any longer.
    ApprovalRequestWithdrawn {
        id: ApprovalId,
    },
    /// An agent's call asks its questions (issue 165): sent by the agent to
    /// the users - to those asked alone if the questions are sensitive.
    QuestionRequested(QuestionRequest),
    /// A user's answers to the questions `id` of agent `agent_id`, sent to
    /// that agent alone; who gave them is the envelope's sender.
    QuestionAnswered {
        id: QuestionId,
        agent_id: AgentId,
        responses: Vec<Response>,
    },
    /// A user declines to answer the questions `id` of agent `agent_id` -
    /// by saying so, or by writing a message instead - sent to that agent
    /// alone.
    QuestionDeclined {
        id: QuestionId,
        agent_id: AgentId,
    },
    /// The agent no longer waits for the answers to its questions `id`:
    /// they were answered or declined, or its turn ended first. Sent to the
    /// users it asked them of - `shown_to`, or every user - so that their
    /// frontends no longer offer to answer.
    QuestionClosed {
        id: QuestionId,
        shown_to: Option<Vec<ActorId>>,
    },
    /// Asks its receiver to respond to the event whose context it carries
    /// (issue 45), for `reason` (issue 439): built by the channel for each
    /// its moderator asks, and recorded in the system's name to them
    /// (`HistoryEntry::ResponseRequested`, issue 417).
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
    PartialMessageGenerated(Message),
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
    /// Streaming text produced by the agent while it is not yet ready to give
    /// its final answer - still deliberating (researching, proposing a plan)
    /// or executing an already-approved plan. Never the final response.
    IntermediatePartialGenerated(Message),
    /// A completed message that still carries tool calls (or proposes a
    /// plan), produced while deliberating or executing an approved plan -
    /// not the final answer.
    IntermediateMessageGenerated(Message),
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
    /// A user asks `participant` - an agent, another user, any actor of the
    /// channel - to respond to the conversation as it stands (issue 278),
    /// without saying anything: sent by the user's actor, which the
    /// moderator turns into the `ResponseRequested` to `participant` alone -
    /// only the moderator asks for a response. The envelope's sender is the
    /// user, its security context theirs, so an agent's turn acts with their
    /// authority, as after a message of theirs; a user is shown the request.
    /// It is deliberate, as a `/wakeup` is: its thread ends being quiet
    /// (issue 557), and an agent is woken as anyone the moderator asks is. Never written
    /// to the history, never shown itself: what remains of it is the answer.
    NudgeRequested {
        participant: ActorId,
    },
    /// A command was carried out (issues 28, 269): `command` is its name
    /// without the slash, `args` what it was given, `output` what it
    /// answered. One of the session - `/agent wakeup` - the envelope's sender is
    /// the user who ran it, sent only when the answer concerns everybody;
    /// one an agent carried out, the sender is the agent, `turn_id` the
    /// turn it was carried out in, and `to` the issuer alone if the answer
    /// is theirs, `None` if it is everybody's - the issuer is the event
    /// context's initiator either way.
    ///
    /// Shown to users, never heard by agents. Recorded by the channel with
    /// its output, to whom it went (`HistoryEntry::CommandExecuted`, issue
    /// 417).
    CommandExecuted {
        command: String,
        args: String,
        output: String,
        to: Option<ActorId>,
        turn_id: Option<TurnId>,
    },
    /// The agent began to carry out the command `command` with `args`,
    /// asked by `to` (issue 299), in the turn `turn_id`: it took it up and
    /// may ask for it. Told to the issuer alone, whatever its answer's
    /// visibility - the answer, `CommandExecuted` or `CommandFailed` with
    /// the same `turn_id`, ends it. Never written to a history.
    CommandStarted {
        command: String,
        args: String,
        to: ActorId,
        turn_id: TurnId,
    },
    /// The agent did not carry out the command `command` (issue 269): it
    /// is none of its own, the issuer may not run it, its arguments are
    /// invalid, or it failed. `reason` is worded for the issuer, `to`, as
    /// `CommandError` words it - never the error itself, which stays in
    /// the log. `turn_id` is the turn it had begun in, if it told the
    /// issuer so (`CommandStarted`). Shown to the issuer alone, and
    /// recorded to them alone (`HistoryEntry::CommandFailed`, issue 417):
    /// nothing else happened.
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
    /// The agent's `activity` in its turn `turn_id` ended (issue 284), and
    /// `output` says what came of it, worded for users. Shown to users,
    /// never heard by agents; the channel records it in its history
    /// (`HistoryEntry::ActivityFinished`), so that it is shown where it
    /// happened.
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
    /// The channel records it in its history (`HistoryEntry::
    /// ParticipantJoined`), and everybody is told - the agents too, which
    /// take note of it without responding -, also whose name it is told in.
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
    /// `participant` is given the channel's history from the position `from`
    /// on as it joins (issues 46, 417): how much of it `by`, called
    /// `by_name`, who added it, granted. Sent by the channel alone, in the
    /// system's name, right before `ParticipantJoined`, to the newcomer
    /// alone, and only if it shares something; recorded in its history
    /// (`HistoryEntry::HistoryShared`), so that what the newcomer was
    /// delivered as it joined is read from there. Its actor has taken that
    /// part in already as it was started (`Actor::catch_up`).
    HistoryShared {
        participant: ActorId,
        from: Position,
        by: ActorId,
        by_name: String,
    },
    /// The thread `thread` was opened at `origin` (issue 557). The envelope's sender is who opened
    /// it. Sent by the channel alone, before anyone founding it joins it, and in no thread but the
    /// whole channel's: recorded in its history (`HistoryEntry::ThreadOpened`) and told to its
    /// users, whose frontends sort what happens by thread; an agent takes no note of it.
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
    /// A chain between agents reached its limit (issue 200): the response
    /// ending in `message` was delivered, but it made nobody respond, since
    /// that would have been more than `max_agent_hops` hops since the last
    /// user's message. `not_asked` are the agents it mentioned, empty if it
    /// mentioned none. Sent by the moderator in the name of
    /// `ActorId::System`, to the users of the channel and to the agents
    /// involved: the sender of the response and those it mentioned.
    ///
    /// Recorded by the channel to whom it was told
    /// (`HistoryEntry::ChainCutOff`, issue 417); an agent takes no note of
    /// it.
    ChainCutOff {
        message: MessageId,
        max_agent_hops: u32,
        not_asked: Vec<ActorId>,
    },
    /// The responder policy could not choose who responds to the response ending in `message`
    /// (issue 441), and nobody was asked: the response was delivered, but nobody answers it unless
    /// someone is mentioned. Sent by the moderator in the name of `ActorId::System`, to the users
    /// of the channel.
    ///
    /// Recorded by the channel to whom it was told (`HistoryEntry::ResponderUndecided`); an agent
    /// takes no note of it.
    ResponderUndecided {
        message: MessageId,
    },
    /// `message` mentioned `mentioned` by name, whom its thread did not draw in (issue 602): they
    /// take no part there once the channel drew in whom it does. Sent by the moderator in the name
    /// of `ActorId::System`, to whoever said it.
    ///
    /// Recorded by the channel to whom it was told (`HistoryEntry::NotDrawnIn`); an agent takes no
    /// note of it.
    NotDrawnIn {
        message: MessageId,
        mentioned: Vec<ActorId>,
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
    /// agent answers anew. It answers `RetryAccepted` or `RetryRefused`.
    RetryRequested {
        target: RetryTarget,
        author: ActorId,
    },
    /// The agent answers again instead of `target` (issues 234, 235): it
    /// takes back what it replaces (`MessageRevoked`) - nothing of a turn
    /// that was under way, which it gave up - and answers in a turn of its
    /// own. Shown to users, and recorded (`HistoryEntry::RetryAccepted`,
    /// issue 417).
    RetryAccepted {
        target: RetryTarget,
    },
    /// The agent does not answer again instead of `target`, for `reason`
    /// (issue 234) - one of a known few, which a user interface words
    /// itself. Shown to users, and recorded (`HistoryEntry::RetryRefused`,
    /// issue 417).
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
    /// sender alone, and recorded to it alone (`HistoryEntry::EventRejected`, issue 417); what was
    /// rejected entered nothing.
    EventRejected {
        rejected: String,
        message: Option<MessageId>,
        reason: Rejection,
    },
    /// The actor an event of `to`'s went to does not take it (issue 567): `refused` names its kind,
    /// `message` the message it was or was about, if any, and `reason` is one of the known few, as
    /// for `EventRejected` - which tells what the channel did not let in, this what an actor did
    /// not take. Sent by that actor to `to` alone, and recorded to it alone
    /// (`HistoryEntry::EventRefused`); what was refused changed nothing there.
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
    /// A user nudged it to go on (issue 278).
    Nudged,
    /// What it responds to mentions it, by its handle or with `@all`.
    Mentioned,
    /// It was given something to read (`GivenToRead`, issue 557): the strongest reason, since a
    /// delegate asks it for what came of a brief, and waits for nothing else.
    Given,
}

/// Who may send an event into a channel (`ActorEvent::sent_by`, issue 658): what the channel's
/// door asks of its sender before anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentBy {
    /// Any actor taking part: what is said and changes of it, answers to questions, requests to
    /// answer again, what an actor did not take - and every kind not named for another
    /// (`ActorEvent::sent_by` names each).
    Anyone,
    /// A person: a command asked of an agent, a nudge, an answer to an approval request.
    User,
    /// An actor that answers in turns of its own: the steps and the end of its turn, a command it
    /// begins or fails, what it was given, a compaction of its context. Whether it does is the
    /// actor's to tell (`Actor::turns`), not its id's: the channel hands it to `admits`.
    Turns,
    /// The channel's approver: what came of an approval request.
    Approver,
    /// A thread's delegate: what it gives to read.
    Delegate,
    /// No actor: the channel's own word - its announcements of a change of who takes part or of a
    /// thread, what it makes of a routing (its notices, its requests to respond) and its
    /// rejections. What it tells in someone's name reaches them too: nothing of theirs is echoed
    /// back to them.
    Channel,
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
            SentBy::Channel => false,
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
    /// What whoever may read its sender's context is given of the event apart from everybody
    /// (issues 628, 630): of a message whose reasoning is the owner's - streaming, complete, or
    /// among the answer of a turn that finished -, the message as published with that reasoning
    /// (`Message::published_with_reasoning`); `None` for anything else, of which they are given
    /// what everybody is (`published`).
    pub fn for_context_readers(&self) -> Option<ActorEvent> {
        let theirs = |message: &Message, wrap: fn(Message) -> ActorEvent| {
            let owners = message.has_owners_reasoning();
            owners.then(|| message.published_with_reasoning().map(wrap)).flatten()
        };
        match self {
            ActorEvent::PartialMessageGenerated(m) => {
                theirs(m, ActorEvent::PartialMessageGenerated)
            }
            ActorEvent::CompleteMessageGenerated(m) => {
                theirs(m, ActorEvent::CompleteMessageGenerated)
            }
            ActorEvent::IntermediatePartialGenerated(m) => {
                theirs(m, ActorEvent::IntermediatePartialGenerated)
            }
            ActorEvent::IntermediateMessageGenerated(m) => {
                theirs(m, ActorEvent::IntermediateMessageGenerated)
            }
            ActorEvent::TurnFinished { turn_id, messages, deferred } => {
                let owners = messages.iter().any(Message::has_owners_reasoning);
                owners.then(|| ActorEvent::TurnFinished {
                    turn_id: *turn_id,
                    messages: messages
                        .iter()
                        .filter_map(Message::published_with_reasoning)
                        .collect(),
                    deferred: *deferred,
                })
            }
            _ => None,
        }
    }

    /// The event as it leaves its sender for the channel (issues 54, 133):
    /// the messages it carries without what only their owner sees
    /// (`Message::published`). `None` if it carried a single message of which
    /// nothing is left to show. Approval requests are left as they are: the
    /// approvers see the arguments of a call they are asked to decide.
    pub fn published(self) -> Option<ActorEvent> {
        let publish =
            |message: Message, wrap: fn(Message) -> ActorEvent| message.published().map(wrap);
        match self {
            ActorEvent::PartialMessageGenerated(m) => {
                publish(m, ActorEvent::PartialMessageGenerated)
            }
            ActorEvent::CompleteMessageGenerated(m) => {
                publish(m, ActorEvent::CompleteMessageGenerated)
            }
            ActorEvent::IntermediatePartialGenerated(m) => {
                publish(m, ActorEvent::IntermediatePartialGenerated)
            }
            ActorEvent::IntermediateMessageGenerated(m) => {
                publish(m, ActorEvent::IntermediateMessageGenerated)
            }
            ActorEvent::MessageModified(m) => publish(m, ActorEvent::MessageModified),
            ActorEvent::GivenToRead { recipient, message } => {
                message.published().map(|message| ActorEvent::GivenToRead { recipient, message })
            }
            ActorEvent::TurnFinished { turn_id, messages, deferred } => {
                Some(ActorEvent::TurnFinished {
                    turn_id,
                    messages: messages.iter().filter_map(Message::published).collect(),
                    deferred,
                })
            }
            // The agent's record of what it read and did to its context.
            ActorEvent::MessageGiven { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. } => None,
            other => Some(other),
        }
    }

    /// Whether a call waits for it (issue 557): an approval or a question, from its request to its
    /// end - what a frontend shows of a thread other than the one it shows
    /// (`Envelope::is_shown_in_line`).
    pub fn is_waited_for(&self) -> bool {
        match self {
            ActorEvent::ApprovalRequested { .. }
            | ActorEvent::ApprovalAnswered { .. }
            | ActorEvent::ApprovalGranted(_)
            | ActorEvent::ApprovalDenied(_)
            | ActorEvent::ApprovalTimedOut(_)
            | ActorEvent::ApprovalRequestWithdrawn { .. }
            | ActorEvent::QuestionRequested(_)
            | ActorEvent::QuestionAnswered { .. }
            | ActorEvent::QuestionDeclined { .. }
            | ActorEvent::QuestionClosed { .. } => true,
            ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::IntermediatePartialGenerated(_)
            | ActorEvent::StateChanged(_)
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::CommandStarted { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::WakeupRequested
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::IntermediateMessageGenerated(_)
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
            | ActorEvent::IntermediatePartialGenerated(_)
            | ActorEvent::StateChanged(_)
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::CommandStarted { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::WakeupRequested
            | ActorEvent::NudgeRequested { .. } => true,
            ActorEvent::ApprovalRequested { .. }
            | ActorEvent::ApprovalGranted(_)
            | ActorEvent::ApprovalDenied(_)
            | ActorEvent::ApprovalTimedOut(_)
            | ActorEvent::ApprovalRequestWithdrawn { .. }
            | ActorEvent::QuestionRequested(_)
            | ActorEvent::QuestionAnswered { .. }
            | ActorEvent::QuestionDeclined { .. }
            | ActorEvent::QuestionClosed { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::IntermediateMessageGenerated(_)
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
            | ActorEvent::ApprovalAnswered { .. }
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
            | ActorEvent::IntermediatePartialGenerated(m)
            | ActorEvent::IntermediateMessageGenerated(m)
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
            | ActorEvent::IntermediatePartialGenerated(m)
            | ActorEvent::IntermediateMessageGenerated(m)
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
            // Why it did not let something in, to its sender alone (issue 304).
            | ActorEvent::EventRejected { .. } => SentBy::Channel,
            // What the channel records of a turn besides its messages, the start of an activity
            // and the end of a step of its plan (issue 284): of one that has turns; what an agent
            // was given to read and a compaction of its context (issue 417). A command asked of an
            // agent is begun and fails as the agent says, in a turn or before one (issues 299,
            // 658).
            ActorEvent::PlanStepStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::CommandStarted { .. }
            | ActorEvent::CommandFailed { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ContextCompacted { .. }
            | ActorEvent::CommandExecuted { turn_id: Some(_), .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::MessageGiven { .. } => SentBy::Turns,
            // A command for an agent (issue 269), a nudge (issue 278), an answer to an approval
            // request (issue 419).
            ActorEvent::CommandRequested { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ApprovalAnswered { .. } => SentBy::User,
            ActorEvent::ApprovalGranted(_)
            | ActorEvent::ApprovalDenied(_)
            | ActorEvent::ApprovalTimedOut(_) => SentBy::Approver,
            // Something given to read by a thread's delegate (issue 557).
            ActorEvent::GivenToRead { .. } => SentBy::Delegate,
            // Every kind named here, each decided for: a new kind decides too.
            ActorEvent::ApprovalRequested { .. }
            | ActorEvent::ApprovalRequestWithdrawn { .. }
            | ActorEvent::QuestionRequested(_)
            | ActorEvent::QuestionAnswered { .. }
            | ActorEvent::QuestionDeclined { .. }
            | ActorEvent::QuestionClosed { .. }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::CompleteMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::IntermediatePartialGenerated(_)
            | ActorEvent::IntermediateMessageGenerated(_)
            | ActorEvent::CommandExecuted { turn_id: None, .. }
            | ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::RetryRequested { .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::EventRefused { .. } => SentBy::Anyone,
        }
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
            ActorEvent::ApprovalRequested { .. } => "ApprovalRequested",
            ActorEvent::ApprovalAnswered { .. } => "ApprovalAnswered",
            ActorEvent::ApprovalGranted(_) => "ApprovalGranted",
            ActorEvent::ApprovalDenied(_) => "ApprovalDenied",
            ActorEvent::ApprovalTimedOut(_) => "ApprovalTimedOut",
            ActorEvent::ApprovalRequestWithdrawn { .. } => "ApprovalRequestWithdrawn",
            ActorEvent::QuestionRequested(_) => "QuestionRequested",
            ActorEvent::QuestionAnswered { .. } => "QuestionAnswered",
            ActorEvent::QuestionDeclined { .. } => "QuestionDeclined",
            ActorEvent::QuestionClosed { .. } => "QuestionClosed",
            ActorEvent::ResponseRequested { .. } => "ResponseRequested",
            ActorEvent::ResponseStarted { .. } => "ResponseStarted",
            ActorEvent::StateChanged(_) => "StateChanged",
            ActorEvent::PartialMessageGenerated(_) => "PartialMessageGenerated",
            ActorEvent::CompleteMessageGenerated(_) => "CompleteMessageGenerated",
            ActorEvent::TurnFinished { .. } => "TurnFinished",
            ActorEvent::WakeupRequested => "WakeupRequested",
            ActorEvent::IntermediatePartialGenerated(_) => "IntermediatePartialGenerated",
            ActorEvent::IntermediateMessageGenerated(_) => "IntermediateMessageGenerated",
            ActorEvent::PlanStepStarted { .. } => "PlanStepStarted",
            ActorEvent::PlanStepFinished { .. } => "PlanStepFinished",
            ActorEvent::TurnGivenUp { .. } => "TurnGivenUp",
            ActorEvent::CommandRequested { .. } => "CommandRequested",
            ActorEvent::NudgeRequested { .. } => "NudgeRequested",
            ActorEvent::CommandStarted { .. } => "CommandStarted",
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
/// a request it does not hold as `Invalid`, one of someone who may not approve as `Forbidden` -,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::testing::make_message;
    use crate::message::MessageRole;
    use crate::tool::testing::make_tool_call;

    #[test]
    fn published_events_carry_redacted_messages() {
        use crate::tool::{ToolCall, ToolVisibility};
        let hidden = Message {
            tool_calls: vec![ToolCall {
                id: None,
                arguments: serde_json::json!({}),
                visibility: ToolVisibility::HIDDEN,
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

    /// Issue 658: who may send an event into a channel is the event's: the channel's own word - an
    /// announcement, a notice of a routing, a request to respond - comes from no actor, what is
    /// said from anyone, a nudge from a person, what an agent was given from one that answers in
    /// turns of its own - as it tells, whatever its id -, and what a delegate gives from a thread's
    /// delegate.
    #[test]
    fn who_may_send_an_event_into_a_channel_is_the_events() {
        use crate::agent::AgentId;
        use crate::user::UserId;
        let (user, agent) = (ActorId::User(UserId::new()), ActorId::Agent(AgentId::new()));
        let delegate = ActorId::Delegate(ThreadId::new());
        let said = make_message(MessageId::new());
        let rules = [
            (ActorEvent::ThreadClosed { thread: ThreadId::new() }, SentBy::Channel),
            (ActorEvent::ResponderUndecided { message: MessageId::new() }, SentBy::Channel),
            (ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }, SentBy::Channel),
            (ActorEvent::CompleteMessageGenerated(said.clone()), SentBy::Anyone),
            (ActorEvent::NudgeRequested { participant: agent }, SentBy::User),
            (ActorEvent::MessageGiven { message: said.clone() }, SentBy::Turns),
            (ActorEvent::GivenToRead { recipient: agent, message: said }, SentBy::Delegate),
        ];
        for (event, rule) in &rules {
            assert_eq!(event.sent_by(), *rule, "{}", event.kind());
        }
        // Of today's actors, the agent's alone answers in turns of its own.
        let senders = [(user, false), (agent, true), (delegate, false)];
        let admitted = |rule: SentBy| senders.map(|(sender, answers)| rule.admits(sender, answers));
        assert_eq!(admitted(SentBy::Channel), [false; 3], "by no actor");
        assert_eq!(admitted(SentBy::Anyone), [true; 3], "by anyone");
        assert_eq!(admitted(SentBy::User), [true, false, false], "by a person");
        assert_eq!(admitted(SentBy::Turns), [false, true, false], "by one that answers in turns");
        assert_eq!(admitted(SentBy::Delegate), [false, false, true], "by a delegate");
        assert!(!SentBy::Turns.admits(agent, false), "not by its id: as it tells");
    }
}
