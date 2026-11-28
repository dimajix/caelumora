//! Histories (issue 258): what was said and how turns went, item by item.

use caelumora_domain::actor::{ActorId, Rejection, RequestReason, RetryTarget};
use caelumora_domain::agent::RetryRefused;
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{ThreadId, ThreadOrigin};
use caelumora_domain::digest::Digest;
use caelumora_domain::history;
use caelumora_domain::history::{HistoryEntry, HistoryField, HistoryPage};
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::query::Filter;
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::work::TurnId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// An item of a history (issue 258), as the API gives it: a message said - `M`, the channel's
/// `Message` or an agent's `HistoryMessageResponse` -, where a step of a turn's plan began (issue
/// 263) or how a turn ended, and whose it was. Written as an object named by its kind:
/// `{"said": …}`, `{"plan_step_started": {…}}`, `{"turn_finished": {…}}`, `{"turn_given_up": {…}}`,
/// `{"command_executed": {…}}`, `{"compacted": {…}}`, `{"withdrawn": {…}}`,
/// `{"participant_joined": {…}}`, `{"participant_left": {…}}`, `{"given_to_read": {…}}`,
/// `{"thread_opened": {…}}`, `{"thread_closed": {…}}`, `{"thread_delegated": {…}}`, and the
/// notices a reader was given (issue 417): `{"command_failed": {…}}`, `{"retry_accepted": {…}}`,
/// `{"retry_refused": {…}}`, `{"chain_cut_off": {…}}`, `{"responder_undecided": {…}}`,
/// `{"not_drawn_in": {…}}`, `{"event_rejected": {…}}`, `{"event_refused": {…}}`,
/// `{"response_requested": {…}}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryItemResponse<M> {
    Said(M),
    TurnFinished {
        turn_id: TurnId,
        actor: ActorId,
        at: DateTime<Utc>,
    },
    TurnGivenUp {
        turn_id: TurnId,
        actor: ActorId,
        reason: GivenUpReason,
        at: DateTime<Utc>,
    },
    PlanStepStarted {
        turn_id: TurnId,
        actor: ActorId,
        step_index: usize,
        total_steps: usize,
        description: String,
        at: DateTime<Utc>,
    },
    /// A command was carried out (issues 269, 417): by an agent in its turn
    /// `turn_id`, or by the session without one; what it answered, to `to`
    /// alone if that is private.
    CommandExecuted {
        turn_id: Option<TurnId>,
        actor: ActorId,
        issuer: ActorId,
        command: String,
        args: String,
        output: String,
        to: Option<ActorId>,
        at: DateTime<Utc>,
    },
    /// An agent replaced its context `from` by `to` in its turn (issue 16);
    /// in an agent's history only.
    Compacted {
        turn_id: TurnId,
        actor: ActorId,
        from: Digest,
        to: Digest,
        at: DateTime<Utc>,
    },
    /// An agent stopped reading the message `message` it was given, a prompt
    /// part that no longer held (issue 537); in an agent's history only.
    Withdrawn {
        message: MessageId,
        at: DateTime<Utc>,
    },
    /// An agent ended an activity of its own accord in its turn, and what
    /// came of it (issue 284).
    ActivityFinished {
        turn_id: TurnId,
        actor: ActorId,
        activity: String,
        output: String,
        at: DateTime<Utc>,
    },
    /// Someone joined the channel, by the act of `by` (issue 408); the
    /// names as they were then.
    ParticipantJoined {
        participant: ActorId,
        name: String,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// Someone left the channel, as `ParticipantJoined` says.
    ParticipantLeft {
        participant: ActorId,
        name: String,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// `by`, the delegate of a thread, gave `recipient` `message` to read and asked it to respond
    /// (issue 557): a brief, or what came of one given back; the message's sender is whoever gave
    /// it.
    GivenToRead {
        recipient: ActorId,
        by: ActorId,
        message: M,
        at: DateTime<Utc>,
    },
    /// The thread `thread` was opened at `origin` by `by`, called `by_name` then (issue 557).
    ThreadOpened {
        thread: ThreadId,
        origin: ThreadOrigin,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// The thread `thread` was closed by `by`, called `by_name` then (issue 557).
    ThreadClosed {
        thread: ThreadId,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// The thread `thread` was delegated to `recipient`, called `recipient_name` then, by `by`,
    /// its giver, called `by_name` then (issue 621).
    ThreadDelegated {
        thread: ThreadId,
        recipient: ActorId,
        recipient_name: String,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// An agent did not carry out a command of `to`'s, for `reason` (issue
    /// 269).
    CommandFailed {
        turn_id: Option<TurnId>,
        actor: ActorId,
        command: String,
        reason: String,
        to: ActorId,
        at: DateTime<Utc>,
    },
    /// An agent answers again instead of `target` (issue 234).
    RetryAccepted {
        target: RetryTarget,
        actor: ActorId,
        at: DateTime<Utc>,
    },
    /// An agent does not answer again instead of `target`, for `reason`.
    RetryRefused {
        target: RetryTarget,
        reason: RetryRefused,
        actor: ActorId,
        at: DateTime<Utc>,
    },
    /// A chain between agents reached its limit (issue 200).
    ChainCutOff {
        message: MessageId,
        max_agent_hops: u32,
        not_asked: Vec<ActorId>,
        at: DateTime<Utc>,
    },
    /// It could not be decided who responds to `message`, and nobody was asked (issue 441).
    ResponderUndecided {
        message: MessageId,
        at: DateTime<Utc>,
    },
    /// `message` mentioned `mentioned` by name, whom its thread did not draw in (issue 602).
    NotDrawnIn {
        message: MessageId,
        mentioned: Vec<ActorId>,
        at: DateTime<Utc>,
    },
    /// What the reader sent was not let into the channel (issue 304).
    EventRejected {
        rejected: String,
        message: Option<MessageId>,
        reason: Rejection,
        at: DateTime<Utc>,
    },
    /// What the reader sent was not taken by `by`, the actor it went to (issue 567).
    EventRefused {
        by: ActorId,
        refused: String,
        message: Option<MessageId>,
        reason: Rejection,
        at: DateTime<Utc>,
    },
    /// The reader was asked to respond, to what `by` said or nudged, for
    /// `reason` (issues 278, 417, 439).
    ResponseRequested {
        by: ActorId,
        reason: RequestReason,
        at: DateTime<Utc>,
    },
}

/// An item of a page of a history (issue 417): the item, and `seq`, the
/// position of the entry that added it - what a client tells it by, and
/// the live event that announced it (the envelope's `position`). Written as
/// the item's object with `"seq"` beside its kind: `{"seq": 7, "said": …}`.
#[derive(Debug, Serialize)]
pub struct HistoryPageItem<M> {
    pub seq: Position,
    /// The thread it happened in (issue 595); absent for what happens in the whole channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadId>,
    #[serde(flatten)]
    pub item: HistoryItemResponse<M>,
}

impl<M> HistoryItemResponse<M> {
    /// The item `entry` of a history (`History::items`), its message
    /// given as `said` makes it; `None` for an entry a reader of a history
    /// is not given - a change, which the message it changed holds.
    pub fn of(entry: HistoryEntry, said: impl FnOnce(Message) -> M) -> Option<Self> {
        match entry {
            // What an agent was given reads, in its history, as it did
            // before its history was its channel's (issue 417).
            HistoryEntry::Said { message } | HistoryEntry::Given { message } => {
                Some(Self::Said(said(message)))
            }
            HistoryEntry::TurnFinished { turn_id, actor, at, .. } => {
                Some(Self::TurnFinished { turn_id, actor, at })
            }
            HistoryEntry::TurnGivenUp { turn_id, actor, reason, at } => {
                Some(Self::TurnGivenUp { turn_id, actor, reason, at })
            }
            HistoryEntry::PlanStepStarted {
                turn_id,
                actor,
                step_index,
                total_steps,
                description,
                at,
            } => Some(Self::PlanStepStarted {
                turn_id,
                actor,
                step_index,
                total_steps,
                description,
                at,
            }),
            HistoryEntry::CommandExecuted {
                turn_id,
                actor,
                issuer,
                command,
                args,
                output,
                to,
                at,
            } => Some(Self::CommandExecuted {
                turn_id,
                actor,
                issuer,
                command,
                args,
                output,
                to,
                at,
            }),
            HistoryEntry::Compacted { turn_id, actor, from, to, at } => {
                Some(Self::Compacted { turn_id, actor, from, to, at })
            }
            HistoryEntry::Withdrawn { message, at } => Some(Self::Withdrawn { message, at }),
            HistoryEntry::ActivityFinished { turn_id, actor, activity, output, at } => {
                Some(Self::ActivityFinished { turn_id, actor, activity, output, at })
            }
            told @ (HistoryEntry::ParticipantJoined { .. }
            | HistoryEntry::ParticipantLeft { .. }
            | HistoryEntry::GivenToRead { .. }
            | HistoryEntry::ThreadOpened { .. }
            | HistoryEntry::ThreadClosed { .. }
            | HistoryEntry::ThreadDelegated { .. }) => Self::told(told, said),
            HistoryEntry::CommandFailed { turn_id, actor, command, reason, to, at } => {
                Some(Self::CommandFailed { turn_id, actor, command, reason, to, at })
            }
            HistoryEntry::RetryAccepted { target, actor, at } => {
                Some(Self::RetryAccepted { target, actor, at })
            }
            HistoryEntry::RetryRefused { target, reason, actor, at } => {
                Some(Self::RetryRefused { target, reason, actor, at })
            }
            HistoryEntry::ChainCutOff { message, max_agent_hops, not_asked, at } => {
                Some(Self::ChainCutOff { message, max_agent_hops, not_asked, at })
            }
            HistoryEntry::ResponderUndecided { message, at } => {
                Some(Self::ResponderUndecided { message, at })
            }
            HistoryEntry::NotDrawnIn { message, mentioned, at } => {
                Some(Self::NotDrawnIn { message, mentioned, at })
            }
            HistoryEntry::EventRejected { rejected, message, reason, at } => {
                Some(Self::EventRejected { rejected, message, reason, at })
            }
            HistoryEntry::EventRefused { by, refused, message, reason, at, .. } => {
                Some(Self::EventRefused { by, refused, message, reason, at })
            }
            HistoryEntry::ResponseRequested { by, reason, at } => {
                Some(Self::ResponseRequested { by, reason, at })
            }
            // What a newcomer was given of the history records a delivery;
            // no client shows it (issue 417).
            HistoryEntry::HistoryShared { .. } => None,
            HistoryEntry::Reclassified { .. }
            | HistoryEntry::Modified { .. }
            | HistoryEntry::Revoked { .. }
            | HistoryEntry::Fitted { .. } => None,
            // Recorded to be delivered again, never in a page (issue 223).
            HistoryEntry::CommandRequested { .. }
            | HistoryEntry::RetryRequested { .. }
            | HistoryEntry::ApprovalRequested { .. }
            | HistoryEntry::ApprovalAnswered { .. }
            | HistoryEntry::ApprovalDecided { .. }
            | HistoryEntry::ApprovalRequestWithdrawn { .. }
            | HistoryEntry::QuestionRequested { .. }
            | HistoryEntry::QuestionClosed { .. } => None,
        }
    }

    /// The item of `entry`, one the channel tells of who took part and what was given to read in
    /// it (`of`): who joined or left (issue 408), what a thread's delegate gave to read, a thread
    /// opened or closed (issue 557) or delegated (issue 621); its message given as `said` makes it.
    fn told(entry: HistoryEntry, said: impl FnOnce(Message) -> M) -> Option<Self> {
        match entry {
            HistoryEntry::ParticipantJoined { participant, name, by, by_name, at, .. } => {
                Some(Self::ParticipantJoined { participant, name, by, by_name, at })
            }
            HistoryEntry::ParticipantLeft { participant, name, by, by_name, at, .. } => {
                Some(Self::ParticipantLeft { participant, name, by, by_name, at })
            }
            HistoryEntry::GivenToRead { recipient, message, by, at } => {
                Some(Self::GivenToRead { recipient, by, message: said(message), at })
            }
            HistoryEntry::ThreadOpened { thread, origin, by, by_name, at } => {
                Some(Self::ThreadOpened { thread, origin, by, by_name, at })
            }
            HistoryEntry::ThreadClosed { thread, by, by_name, at } => {
                Some(Self::ThreadClosed { thread, by, by_name, at })
            }
            HistoryEntry::ThreadDelegated {
                thread,
                recipient,
                recipient_name,
                by,
                by_name,
                at,
            } => Some(Self::ThreadDelegated { thread, recipient, recipient_name, by, by_name, at }),
            // `of` hands the entries above alone.
            _ => None,
        }
    }
}

/// How many items a page of a history holds unless asked for fewer or more.
const PAGE_ITEMS: usize = 50;

/// The most items a page of a history holds.
const MAX_PAGE_ITEMS: usize = 200;

/// Which page of a history to read (issue 218): `?before=<position>` - the `earlier` of the page
/// after it; without it, the last page - and `&limit=<items>`; with `&thread=<id>`, a page of one
/// thread (issue 557); with `&attachments=true`, a page of the messages carrying attachments alone
/// (issue 509).
#[derive(Debug, Default, Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    pub before: Option<Position>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub attachments: bool,
    /// The thread whose page it is (issue 557), with what happens in the whole channel; if not
    /// asked, what whoever reads the page reads by - every thread of an agent's history, the line's
    /// view of the channel's.
    #[serde(default)]
    pub thread: Option<ThreadId>,
}

impl HistoryQuery {
    /// How many items the page holds: as asked, between one and
    /// `MAX_PAGE_ITEMS`; `PAGE_ITEMS` if not asked.
    pub fn limit(&self) -> usize {
        self.limit.map_or(PAGE_ITEMS, |limit| limit.clamp(1, MAX_PAGE_ITEMS))
    }

    /// The condition the page is read by: the items of the thread and the messages carrying
    /// attachments, as far as asked for.
    pub fn filter(&self) -> Option<Filter<HistoryField>> {
        let thread = self.thread.map(Filter::in_thread);
        Filter::all_given([thread, self.attachments.then(Filter::with_attachments)])
    }
}

/// A page of a history (issue 218), as the API gives it: its items, oldest
/// first, each with its position, and `earlier`, what to ask for the page
/// before it with (`?before=`) - `null` if there is none.
#[derive(Debug, Serialize)]
pub struct HistoryPageResponse<M> {
    pub items: Vec<HistoryPageItem<M>>,
    pub earlier: Option<Position>,
}

impl<M> HistoryPageResponse<M> {
    /// `page`, its messages given as `said` makes them from the message and
    /// whether what it was produced from is recorded
    /// (`HistoryEntry::context`).
    pub fn of(page: HistoryPage, mut said: impl FnMut(Message, bool) -> M) -> Self {
        let items = page
            .items
            .into_iter()
            .filter_map(|history::HistoryPageItem { seq, thread, entry }| {
                let recorded = entry.context().is_some();
                HistoryItemResponse::of(entry, |message| said(message, recorded))
                    .map(|item| HistoryPageItem { seq, thread, item })
            })
            .collect();
        Self { items, earlier: page.earlier }
    }
}

/// A message of an agent's history (issue 207) - offered to it or said by
/// it - with whether its context can be shown (`has_context`: the agent
/// produced it, and what it saw then is recorded) and whether it was passed
/// on to the agent's transcript (`in_transcript`: not if its perceive
/// processors dropped it).
#[derive(Debug, Serialize)]
pub struct HistoryMessageResponse {
    pub message: Message,
    pub has_context: bool,
    pub in_transcript: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::digest;
    use caelumora_domain::user::UserId;

    /// Issue 509: a page of a history is read by a condition only where it is asked for.
    #[test]
    fn the_messages_carrying_attachments_are_read_as_asked_for() {
        assert_eq!(HistoryQuery::default().filter(), None);
        assert_eq!(
            HistoryQuery { attachments: true, ..Default::default() }.filter(),
            Some(Filter::with_attachments())
        );
        let thread = ThreadId::new();
        assert_eq!(
            HistoryQuery { thread: Some(thread), ..Default::default() }.filter(),
            Some(Filter::in_thread(thread)),
            "issue 557: a page of one thread"
        );
        assert_eq!(
            HistoryQuery { thread: Some(thread), attachments: true, ..Default::default() }.filter(),
            Some(Filter::all_of([Filter::in_thread(thread), Filter::with_attachments()]))
        );
    }

    /// Issue 557: what came back from a thread and which threads were opened, closed and
    /// delegated (issue 621) are items, named by their kind.
    #[test]
    fn what_came_back_from_a_thread_and_its_opening_closing_and_delegation_are_items() {
        let thread = ThreadId::new();
        let by = ActorId::Delegate(ThreadId::new());
        let at = Utc::now();
        let message = Message::new(Classification::CHANNEL_DEFAULT);
        let kind_of = |entry| {
            let item = HistoryItemResponse::of(entry, |m| m).expect("an item");
            let json = serde_json::to_value(item).unwrap();
            json.as_object().unwrap().keys().next().unwrap().clone()
        };
        let recipient = ActorId::default();
        let given = HistoryEntry::GivenToRead { recipient, message, by, at };
        assert_eq!(kind_of(given), "given_to_read");
        let origin = ThreadOrigin { thread: ThreadId::new(), message: MessageId::new() };
        let by_name = "lead".to_string();
        let opened =
            HistoryEntry::ThreadOpened { thread, origin, by, by_name: by_name.clone(), at };
        assert_eq!(kind_of(opened), "thread_opened");
        assert_eq!(
            kind_of(HistoryEntry::ThreadClosed { thread, by, by_name: by_name.clone(), at }),
            "thread_closed"
        );
        let recipient_name = "helper".to_string();
        let delegated =
            HistoryEntry::ThreadDelegated { thread, recipient, recipient_name, by, by_name, at };
        assert_eq!(kind_of(delegated), "thread_delegated");
        // Issue 602: whom a message mentioned by name but its thread did not draw in.
        let mentioned = vec![ActorId::default()];
        let not_drawn_in = HistoryEntry::NotDrawnIn { message: MessageId::new(), mentioned, at };
        assert_eq!(kind_of(not_drawn_in), "not_drawn_in");
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    fn a_history_is_given_as_its_messages_and_how_turns_ended() {
        use caelumora_domain::turn::GivenUpReason;
        let turn = TurnId::new();
        let actor = ActorId::default();
        let said = HistoryItemResponse::of(
            HistoryEntry::Said { message: Message::new(Classification::CHANNEL_DEFAULT) },
            |m| m,
        )
        .unwrap();
        assert!(
            serde_json::to_value(said).unwrap()["said"]["id"].is_string(),
            "the message itself"
        );
        let given_up = HistoryItemResponse::<Message>::of(
            HistoryEntry::TurnGivenUp {
                turn_id: turn,
                actor,
                reason: GivenUpReason::Failed { message: "boom".to_string() },
                at: Utc::now(),
            },
            |m| m,
        )
        .unwrap();
        let json = serde_json::to_value(given_up).unwrap();
        assert_eq!(
            json["turn_given_up"]["reason"],
            serde_json::json!({ "kind": "failed", "message": "boom" })
        );
        assert_eq!(json["turn_given_up"]["turn_id"], serde_json::json!(turn));
        let step = HistoryItemResponse::<Message>::of(
            HistoryEntry::PlanStepStarted {
                turn_id: turn,
                actor,
                step_index: 1,
                total_steps: 3,
                description: "second".to_string(),
                at: Utc::now(),
            },
            |m| m,
        )
        .unwrap();
        let json = serde_json::to_value(step).unwrap();
        assert_eq!(
            (
                json["plan_step_started"]["step_index"].clone(),
                json["plan_step_started"]["total_steps"].clone()
            ),
            (serde_json::json!(1), serde_json::json!(3))
        );
        assert_eq!(json["plan_step_started"]["description"], "second");
        let issuer = ActorId::User(UserId::new());
        let command = HistoryItemResponse::<Message>::of(
            HistoryEntry::CommandExecuted {
                turn_id: Some(turn),
                actor,
                issuer,
                command: "compact".to_string(),
                args: String::new(),
                output: "done".to_string(),
                to: None,
                at: Utc::now(),
            },
            |m| m,
        )
        .unwrap();
        let thread = ThreadId::new();
        let item = HistoryPageItem { seq: Position::new(7), thread: Some(thread), item: command };
        let json = serde_json::to_value(item).unwrap();
        assert_eq!(
            (
                json["seq"].clone(),
                json["thread"].clone(),
                json["command_executed"]["command"].clone(),
                json["command_executed"]["output"].clone()
            ),
            (
                serde_json::json!(7),
                serde_json::json!(thread.to_string()),
                serde_json::json!("compact"),
                serde_json::json!("done")
            ),
            "beside its kind, its position and its thread"
        );
        assert_eq!(json["command_executed"]["issuer"], serde_json::to_value(issuer).unwrap());
        let (from, to) = (digest::content(b"before"), digest::content(b"after"));
        let compacted = HistoryItemResponse::<Message>::of(
            HistoryEntry::Compacted { turn_id: turn, actor, from, to, at: Utc::now() },
            |m| m,
        )
        .unwrap();
        let json = serde_json::to_value(compacted).unwrap();
        assert_eq!(
            (json["compacted"]["from"].clone(), json["compacted"]["to"].clone()),
            (serde_json::to_value(from).unwrap(), serde_json::to_value(to).unwrap())
        );
        let part = MessageId::new();
        let withdrawn = HistoryItemResponse::<Message>::of(
            HistoryEntry::Withdrawn { message: part, at: Utc::now() },
            |m| m,
        )
        .expect("an item of its own, where the agent stopped reading the part");
        let json = serde_json::to_value(withdrawn).unwrap();
        assert_eq!(json["withdrawn"]["message"], serde_json::to_value(part).unwrap());
        let finished = HistoryItemResponse::<Message>::of(
            HistoryEntry::ActivityFinished {
                turn_id: turn,
                actor,
                activity: "compacting its context".to_string(),
                output: "done".to_string(),
                at: Utc::now(),
            },
            |m| m,
        )
        .unwrap();
        let json = serde_json::to_value(finished).unwrap();
        assert_eq!(
            (
                json["activity_finished"]["activity"].clone(),
                json["activity_finished"]["output"].clone()
            ),
            (serde_json::json!("compacting its context"), serde_json::json!("done"))
        );
        let joined = HistoryItemResponse::<Message>::of(
            HistoryEntry::ParticipantJoined {
                participant: issuer,
                name: "bob".to_string(),
                by: actor,
                by_name: "alice".to_string(),
                at: Utc::now(),
                into_channel: false,
            },
            |m| m,
        )
        .unwrap();
        let json = serde_json::to_value(joined).unwrap();
        assert_eq!(
            (
                json["participant_joined"]["name"].clone(),
                json["participant_joined"]["by_name"].clone()
            ),
            (serde_json::json!("bob"), serde_json::json!("alice"))
        );
        let left = HistoryItemResponse::<Message>::of(
            HistoryEntry::ParticipantLeft {
                participant: issuer,
                name: "bob".to_string(),
                by: issuer,
                by_name: "bob".to_string(),
                until: Position::new(3),
                at: Utc::now(),
                out_of_channel: false,
            },
            |m| m,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(left).unwrap()["participant_left"]["by"],
            serde_json::to_value(issuer).unwrap()
        );
        assert!(
            HistoryItemResponse::<Message>::of(
                HistoryEntry::Fitted { channel: Classification::PUBLIC },
                |m| m
            )
            .is_none(),
            "a change is in the message it changed"
        );
    }
}
