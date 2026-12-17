//! Histories (issue 258): what was said and how turns went, item by item.

use caelumora_domain::actor::RetryRefused;
use caelumora_domain::actor::{
    ActorEvent, ActorId, Envelope, Rejection, RequestReason, RetryTarget,
};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{GivenBack, ThreadId, ThreadOrigin};
use caelumora_domain::digest::Digest;
use caelumora_domain::history::{HistoryField, HistoryPage};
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
    /// (issue 557): a brief, or what came of one given back - then `back`, the brief it is of and
    /// what came of it (issue 690); the message's sender is whoever gave it.
    GivenToRead {
        recipient: ActorId,
        by: ActorId,
        message: M,
        #[serde(skip_serializing_if = "Option::is_none")]
        back: Option<GivenBack>,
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
    /// The item `envelope` of a history (`HistoryPage`), as its event and its head tell it: who did
    /// it - its sender, called by its name then -, who caused it, and when; its message given as
    /// `said` makes it. `None` for what is no item of a history (`ActorEvent::is_item`) - a change,
    /// which the message it changed holds, what is recorded to be delivered again alone (issue
    /// 223) -, and for what a newcomer was given, which no client shows (issue 417).
    pub fn of(envelope: Envelope, said: impl FnOnce(Message) -> M) -> Option<Self> {
        let Envelope { timestamp: at, context, event } = envelope;
        let actor = context.sender_id;
        let by_name = context.sender_name;
        match event {
            // What an agent was given reads, in its history, as it did
            // before its history was its channel's (issue 417).
            ActorEvent::CompleteMessageGenerated(message)
            | ActorEvent::MessageGiven { message } => Some(Self::Said(said(message))),
            ActorEvent::TurnFinished { turn_id, .. } => {
                Some(Self::TurnFinished { turn_id, actor, at })
            }
            ActorEvent::TurnGivenUp { turn_id, reason } => {
                Some(Self::TurnGivenUp { turn_id, actor, reason, at })
            }
            ActorEvent::PlanStepStarted { turn_id, step_index, total_steps, description } => {
                Some(Self::PlanStepStarted {
                    turn_id,
                    actor,
                    step_index,
                    total_steps,
                    description,
                    at,
                })
            }
            ActorEvent::CommandExecuted { command, args, output, to, turn_id } => {
                Some(Self::CommandExecuted {
                    turn_id,
                    actor,
                    issuer: context.initiator_id,
                    command,
                    args,
                    output,
                    to,
                    at,
                })
            }
            ActorEvent::ContextCompacted { turn_id, from, to } => {
                Some(Self::Compacted { turn_id, actor, from, to, at })
            }
            ActorEvent::MessageWithdrawn { message, at } => Some(Self::Withdrawn { message, at }),
            ActorEvent::ActivityFinished { turn_id, activity, output } => {
                Some(Self::ActivityFinished { turn_id, actor, activity, output, at })
            }
            // Who joined or left (issue 408), what a thread's delegate gave to read, a thread
            // opened, closed (issue 557) or delegated (issue 621): told by whose act.
            ActorEvent::ParticipantJoined { participant, name, .. } => {
                Some(Self::ParticipantJoined { participant, name, by: actor, by_name, at })
            }
            ActorEvent::ParticipantLeft { participant, name, .. } => {
                Some(Self::ParticipantLeft { participant, name, by: actor, by_name, at })
            }
            ActorEvent::GivenToRead { recipient, message, back } => {
                let message = said(message);
                Some(Self::GivenToRead { recipient, by: actor, message, back, at })
            }
            ActorEvent::ThreadOpened { thread, origin } => {
                Some(Self::ThreadOpened { thread, origin, by: actor, by_name, at })
            }
            ActorEvent::ThreadClosed { thread } => {
                Some(Self::ThreadClosed { thread, by: actor, by_name, at })
            }
            ActorEvent::ThreadDelegated { thread, recipient, recipient_name } => {
                Some(Self::ThreadDelegated {
                    thread,
                    recipient,
                    recipient_name,
                    by: actor,
                    by_name,
                    at,
                })
            }
            ActorEvent::CommandFailed { command, reason, to, turn_id } => {
                Some(Self::CommandFailed { turn_id, actor, command, reason, to, at })
            }
            ActorEvent::RetryAccepted { target } => Some(Self::RetryAccepted { target, actor, at }),
            ActorEvent::RetryRefused { target, reason } => {
                Some(Self::RetryRefused { target, reason, actor, at })
            }
            ActorEvent::ChainCutOff { message, max_agent_hops, not_asked } => {
                Some(Self::ChainCutOff { message, max_agent_hops, not_asked, at })
            }
            ActorEvent::ResponderUndecided { message } => {
                Some(Self::ResponderUndecided { message, at })
            }
            ActorEvent::NotDrawnIn { message, mentioned } => {
                Some(Self::NotDrawnIn { message, mentioned, at })
            }
            ActorEvent::EventRejected { rejected, message, reason } => {
                Some(Self::EventRejected { rejected, message, reason, at })
            }
            ActorEvent::EventRefused { refused, message, reason, .. } => {
                Some(Self::EventRefused { by: actor, refused, message, reason, at })
            }
            // Of what `by` said or nudged: the head of a request is that of what it asks about.
            ActorEvent::ResponseRequested { reason } => {
                Some(Self::ResponseRequested { by: actor, reason, at })
            }
            // What a newcomer was given of the history records a delivery; no client shows it
            // (issue 417). No other event is an item (`ActorEvent::is_item`), as a test holds.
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
    /// (`ActorEvent::produced_from`).
    pub fn of(page: HistoryPage, mut said: impl FnMut(Message, bool) -> M) -> Self {
        let items = page
            .items
            .into_iter()
            .filter_map(|envelope| {
                let (seq, thread) = (envelope.context.position?, envelope.thread());
                let recorded = envelope.event.produced_from().is_some();
                HistoryItemResponse::of(envelope, |message| said(message, recorded))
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
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::channel::Outcome;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::digest;
    use caelumora_domain::user::UserId;
    use chrono::Duration;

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

    /// `event`, sent by `by`, called `by_name`, in its own name.
    fn sent(by: ActorId, by_name: &str, event: ActorEvent) -> Envelope {
        Envelope::new(EventContext::new(Default::default(), Default::default(), by, by_name), event)
    }

    /// Issue 557: what came back from a thread and which threads were opened, closed and
    /// delegated (issue 621) are items, named by their kind.
    #[test]
    fn what_came_back_from_a_thread_and_its_opening_closing_and_delegation_are_items() {
        let thread = ThreadId::new();
        let by = ActorId::Delegate(ThreadId::new());
        let message = Message::new(Classification::CHANNEL_DEFAULT);
        let kind_of = |event| {
            let item = HistoryItemResponse::of(sent(by, "lead", event), |m| m).expect("an item");
            let json = serde_json::to_value(item).unwrap();
            json.as_object().unwrap().keys().next().unwrap().clone()
        };
        let recipient = ActorId::default();
        let given = ActorEvent::GivenToRead { recipient, message, back: None };
        assert_eq!(kind_of(given), "given_to_read");
        let origin = ThreadOrigin { thread: ThreadId::new(), message: MessageId::new() };
        assert_eq!(kind_of(ActorEvent::ThreadOpened { thread, origin }), "thread_opened");
        assert_eq!(kind_of(ActorEvent::ThreadClosed { thread }), "thread_closed");
        let recipient_name = "helper".to_string();
        let delegated = ActorEvent::ThreadDelegated { thread, recipient, recipient_name };
        assert_eq!(kind_of(delegated), "thread_delegated");
        // Issue 602: whom a message mentioned by name but its thread did not draw in.
        let mentioned = vec![ActorId::default()];
        let not_drawn_in = ActorEvent::NotDrawnIn { message: MessageId::new(), mentioned };
        assert_eq!(kind_of(not_drawn_in), "not_drawn_in");
    }

    /// Issue 650: every item of a history is an item of the API - but what a newcomer was given,
    /// which no client shows -, and nothing else is.
    #[test]
    fn what_a_history_counts_as_an_item_is_one() {
        use caelumora_domain::history::testing::recorded_events;
        let (agent, user) = (ActorId::Agent(Default::default()), ActorId::User(UserId::new()));
        for (sender, event) in recorded_events(agent, user) {
            let kind = event.kind();
            let item = event.is_item() && !matches!(event, ActorEvent::HistoryShared { .. });
            let given = HistoryItemResponse::of(sent(sender, "", event), |m| m);
            assert_eq!(given.is_some(), item, "{kind}");
        }
    }

    /// Issue 650: an item tells who did it, by which name, on whose word and when by the head of
    /// the envelope it came in - but where its event has a time of its own.
    #[test]
    fn an_item_tells_who_did_it_and_when_by_its_envelope() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let mut joined = sent(
            alice,
            "alice",
            ActorEvent::ParticipantJoined {
                participant: bob,
                name: "bob".to_string(),
                into_channel: false,
            },
        );
        joined.context.initiator_id = bob;
        let at = joined.timestamp;
        let json = serde_json::to_value(HistoryItemResponse::<Message>::of(joined, |m| m)).unwrap();
        assert_eq!(
            (
                json["participant_joined"]["by"].clone(),
                json["participant_joined"]["by_name"].clone(),
                json["participant_joined"]["at"].clone()
            ),
            (
                serde_json::to_value(alice).unwrap(),
                serde_json::json!("alice"),
                serde_json::to_value(at).unwrap()
            )
        );
        assert_eq!(json["participant_joined"]["name"], "bob", "whom, as named then");
        let field = |by: ActorId, event: ActorEvent, kind: &str, field: &str| {
            let item = HistoryItemResponse::<Message>::of(sent(by, "", event), |m| m);
            serde_json::to_value(item).unwrap()[kind][field].clone()
        };
        let by = serde_json::to_value(alice).unwrap();
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::Nudged };
        assert_eq!(field(alice, asked, "response_requested", "by"), by, "who asked");
        let refused = ActorEvent::EventRefused {
            to: bob,
            refused: "InquiryAnswered".to_string(),
            message: None,
            reason: Rejection::Forbidden,
        };
        assert_eq!(field(alice, refused, "event_refused", "by"), by, "who did not take it");
        let message = Message::new(Classification::CHANNEL_DEFAULT);
        let brief =
            ActorEvent::GivenToRead { recipient: bob, message: message.clone(), back: None };
        assert_eq!(field(alice, brief.clone(), "given_to_read", "by"), by, "who gave it");
        let of_none = field(alice, brief, "given_to_read", "back");
        assert!(of_none.is_null(), "a brief tells of no brief");
        let back = GivenBack { calling_message: MessageId::new(), outcome: Outcome::Answered };
        let given = ActorEvent::GivenToRead { recipient: bob, message, back: Some(back) };
        let of = field(alice, given, "given_to_read", "back");
        assert_eq!(of, serde_json::to_value(back).unwrap(), "what is given back, of its brief");
        let stopped = Utc::now() - Duration::seconds(60);
        let withdrawn = ActorEvent::MessageWithdrawn { message: MessageId::new(), at: stopped };
        assert_eq!(
            field(alice, withdrawn, "withdrawn", "at"),
            serde_json::to_value(stopped).unwrap(),
            "when it stopped reading the part, not when that was sent"
        );
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    fn a_history_is_given_as_its_messages_and_how_turns_ended() {
        use caelumora_domain::turn::GivenUpReason;
        let turn = TurnId::new();
        let actor = ActorId::Agent(Default::default());
        let item = |event| HistoryItemResponse::<Message>::of(sent(actor, "agent", event), |m| m);
        let said = HistoryItemResponse::of(
            sent(
                actor,
                "agent",
                ActorEvent::CompleteMessageGenerated(Message::new(Classification::CHANNEL_DEFAULT)),
            ),
            |m| m,
        )
        .unwrap();
        assert!(
            serde_json::to_value(said).unwrap()["said"]["id"].is_string(),
            "the message itself"
        );
        let given_up = item(ActorEvent::TurnGivenUp {
            turn_id: turn,
            reason: GivenUpReason::Failed { message: "boom".to_string() },
        })
        .unwrap();
        let json = serde_json::to_value(given_up).unwrap();
        assert_eq!(
            json["turn_given_up"]["reason"],
            serde_json::json!({ "kind": "failed", "message": "boom" })
        );
        assert_eq!(json["turn_given_up"]["turn_id"], serde_json::json!(turn));
        assert_eq!(json["turn_given_up"]["actor"], serde_json::to_value(actor).unwrap());
        let step = item(ActorEvent::PlanStepStarted {
            turn_id: turn,
            step_index: 1,
            total_steps: 3,
            description: "second".to_string(),
        })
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
        let mut carried_out = sent(
            actor,
            "agent",
            ActorEvent::CommandExecuted {
                command: "compact".to_string(),
                args: String::new(),
                output: "done".to_string(),
                to: None,
                turn_id: Some(turn),
            },
        );
        carried_out.context.initiator_id = issuer;
        let command = HistoryItemResponse::<Message>::of(carried_out, |m| m).unwrap();
        let thread = ThreadId::new();
        let item_of_page =
            HistoryPageItem { seq: Position::new(7), thread: Some(thread), item: command };
        let json = serde_json::to_value(item_of_page).unwrap();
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
        let compacted = item(ActorEvent::ContextCompacted { turn_id: turn, from, to }).unwrap();
        let json = serde_json::to_value(compacted).unwrap();
        assert_eq!(
            (json["compacted"]["from"].clone(), json["compacted"]["to"].clone()),
            (serde_json::to_value(from).unwrap(), serde_json::to_value(to).unwrap())
        );
        let part = MessageId::new();
        let withdrawn = item(ActorEvent::MessageWithdrawn { message: part, at: Utc::now() })
            .expect("an item of its own, where the agent stopped reading the part");
        let json = serde_json::to_value(withdrawn).unwrap();
        assert_eq!(json["withdrawn"]["message"], serde_json::to_value(part).unwrap());
        let finished = item(ActorEvent::ActivityFinished {
            turn_id: turn,
            activity: "compacting its context".to_string(),
            output: "done".to_string(),
        })
        .unwrap();
        let json = serde_json::to_value(finished).unwrap();
        assert_eq!(
            (
                json["activity_finished"]["activity"].clone(),
                json["activity_finished"]["output"].clone()
            ),
            (serde_json::json!("compacting its context"), serde_json::json!("done"))
        );
        let left = HistoryItemResponse::<Message>::of(
            sent(
                issuer,
                "bob",
                ActorEvent::ParticipantLeft {
                    participant: issuer,
                    name: "bob".to_string(),
                    until: Position::new(3),
                    out_of_channel: false,
                },
            ),
            |m| m,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(left).unwrap()["participant_left"]["by"],
            serde_json::to_value(issuer).unwrap()
        );
        assert!(
            item(ActorEvent::ChannelFitted { channel: Classification::PUBLIC }).is_none(),
            "a change is in the message it changed"
        );
    }
}
