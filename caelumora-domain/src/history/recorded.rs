//! An entry as it is recorded (issue 417, `Recorded`): whose envelope it was, whom it went to - as
//! a moderator decides it (`Audience`), resolved as it is recorded (`Recipients`) - and the head of
//! the envelope it came in, so that it is delivered again as it came (issue 223); and what a reader
//! is given of it (`Recorded::seen_by`, `Recorded::as_seen_by`).

use super::{Attended, HistoryEntry, Reader, Takes, EVERY_POSITION};
use crate::actor::{ActorId, Envelope, EventContext};
use crate::agent::AgentId;
use crate::chain::Position;
use crate::channel::ThreadId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Not;

/// What happened in a channel, recorded (issue 417): the entry, the actor
/// whose envelope it was - the system for what the channel says itself -,
/// whom it went to, resolved as it was recorded into what a store filters by
/// (`Recipients`), and the head of the envelope it came in (issue 223): its
/// context and when it was sent - what it is delivered again with from the
/// history (`envelope`). The chain's entry of a `History`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recorded {
    pub entry: HistoryEntry,
    pub sender: ActorId,
    pub recipients: Recipients,
    /// The context of the envelope as it entered the channel, without a
    /// position, which is the chain's. Its sender is the envelope's - for a
    /// request to respond, whose context it carries, while `sender` is the
    /// system, in whose name it is recorded.
    pub context: EventContext,
    pub timestamp: DateTime<Utc>,
}

/// What a range of a history - as recorded, or as a reader is given it -
/// folds by (`fold`).
impl AsRef<HistoryEntry> for Recorded {
    fn as_ref(&self) -> &HistoryEntry {
        &self.entry
    }
}

/// Whom something in a channel goes to, as a moderator decides it (issues
/// 417, 418).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// Everyone it goes to, by the rule every channel delivers by
    /// (`Envelope::recipients`, read off an entry as `HistoryEntry::recipients`).
    #[default]
    Everybody,
    /// These alone; nobody if empty.
    Only(Vec<ActorId>),
}

/// Whom something in a channel goes to, resolved as it is recorded (issue 417): every participant
/// that takes in the channel as it names at the time and place - whoever's range holds the entry's
/// position, of one that takes in its threads in the thread it happened in, or any for the whole
/// channel (issue 557, `reaches`) -, the channel's approvers, and whom it names, participant or
/// not. What a store filters by - for a
/// database, a `WHERE` over the kept item and where the reader took part (`Recorded::seen_by`);
/// and, read off an envelope, whom a channel delivers it to (`Envelope::recipients`, `goes_to`).
/// Nobody if it names nobody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipients {
    /// Every participant that took part at the time and takes in the whole channel
    /// (`Takes::Channel`).
    #[serde(default, skip_serializing_if = "Not::not")]
    pub watchers: bool,
    /// Every participant that took part at the time and takes in its threads (`Takes::Threads`),
    /// in the thread it happened in (issue 557).
    #[serde(default, skip_serializing_if = "Not::not")]
    pub hearers: bool,
    /// The channel's approvers: its own actors, no participants (issue
    /// 420), and so of no range - there all along.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub approvers: bool,
    /// These by name, participant or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<ActorId>,
}

impl Recipients {
    /// Nobody.
    pub const NOBODY: Recipients =
        Recipients { watchers: false, hearers: false, approvers: false, named: Vec::new() };

    /// Every watcher that took part at the time, and every hearer too if `hearers`.
    pub fn participants(hearers: bool) -> Self {
        Self { watchers: true, hearers, ..Self::NOBODY }
    }

    /// The channel's approvers.
    pub const APPROVERS: Recipients =
        Recipients { watchers: false, hearers: false, approvers: true, named: Vec::new() };

    /// `named` alone.
    pub fn only(named: Vec<ActorId>) -> Self {
        Self { named, ..Self::NOBODY }
    }

    /// The persons among `named` alone, by name, participant or not: what is asked of a person or
    /// told them alone - a question, an approval they are to give - is a person's, whichever way
    /// they take in the channel.
    pub fn persons_among(named: impl IntoIterator<Item = ActorId>) -> Self {
        Self::only(named.into_iter().filter(|actor| matches!(actor, ActorId::User(_))).collect())
    }

    /// The agents among `named` alone, by name: what is asked of an agent alone - a command, a
    /// request to answer again (issues 234, 269) - goes to nobody else it names.
    pub fn agents_among(named: impl IntoIterator<Item = ActorId>) -> Self {
        Self::only(named.into_iter().filter(|actor| matches!(actor, ActorId::Agent(_))).collect())
    }

    /// Whether it goes to `actor`, which takes in the channel as `takes` says and takes part in
    /// `threads` now, having happened in `happened_in` - `None`: in the whole channel -: as
    /// `reaches` decides for one that takes part all along (issues 557, 602).
    pub fn goes_to(
        &self,
        actor: ActorId,
        takes: Takes,
        threads: &BTreeSet<ThreadId>,
        happened_in: Option<ThreadId>,
    ) -> bool {
        let now: Vec<Attended> =
            threads.iter().map(|&thread| Attended { thread, range: EVERY_POSITION }).collect();
        self.reaches(actor, takes, Position::START, happened_in, &now)
    }

    /// Whether it goes to every participant that takes in the channel as `takes` says, `actor`
    /// being a participant - an approver is reached as one, a delegate as `reaches` says.
    fn takes_in(&self, actor: ActorId, takes: Takes) -> bool {
        match actor {
            ActorId::User(_) | ActorId::Agent(_) => match takes {
                Takes::Channel => self.watchers,
                Takes::Threads => self.hearers,
            },
            ActorId::Approver(_) | ActorId::Delegate(_) | ActorId::System | ActorId::None => false,
        }
    }

    /// Whether it reached `actor`, which takes in the channel as `takes` says, at the position
    /// `seq`, having happened in `happened_in` - `None`: in the whole channel -, `attended` being
    /// where `actor` took part (issue 557): by name; as an approver; as a delegate, what goes to
    /// the watchers and happened in its thread or the whole channel - what it waits for, the
    /// recipient's answer; as a participant that takes in the whole channel while it took part, as
    /// one that takes in its threads while it took part in that thread, or in any for what
    /// happened in the whole channel (`Attended::holds`). One that takes in its threads hears
    /// them, while one that takes in the whole channel is given everything of it and sorts it by
    /// thread.
    fn reaches(
        &self,
        actor: ActorId,
        takes: Takes,
        seq: Position,
        happened_in: Option<ThreadId>,
        attended: &[Attended],
    ) -> bool {
        let while_taking_part = || match takes {
            Takes::Threads => attended.iter().any(|at| at.holds(seq, happened_in)),
            Takes::Channel => attended.iter().any(|at| at.range.contains(&seq)),
        };
        let its_thread = matches!(
            actor,
            ActorId::Delegate(thread)
                if happened_in.is_none_or(|happened_in| happened_in == thread)
        );
        self.named.contains(&actor)
            || (self.approvers && matches!(actor, ActorId::Approver(_)))
            || (self.watchers && its_thread)
            || (self.takes_in(actor, takes) && while_taking_part())
    }
}

impl Recorded {
    /// `entry`, sent by `sender` to `audience` - to everybody resolved into whom it goes to by
    /// the rule every channel delivers by (`HistoryEntry::recipients`) -, recorded by its holder
    /// itself with `context` as the head of its envelope - where it happened and in which chain -,
    /// without a position, now: what `of` records, of no envelope (issue 599).
    pub fn new(
        entry: HistoryEntry,
        sender: ActorId,
        audience: Audience,
        context: &EventContext,
    ) -> Self {
        let context = EventContext { position: None, ..context.clone() };
        Self::with_head(entry, sender, audience, context, Utc::now())
    }

    /// What a channel records of `envelope` (issue 223): the entry it
    /// records (`Envelope::entry`), sent by `sender` - the system for a
    /// request to respond, else the envelope's sender - to `audience`,
    /// with the envelope's context and time; `None` if nothing of it is
    /// recorded.
    pub fn of(envelope: &Envelope, sender: ActorId, audience: Audience) -> Option<Self> {
        let context = EventContext { position: None, ..envelope.context.clone() };
        Some(Self::with_head(envelope.entry()?, sender, audience, context, envelope.timestamp))
    }

    fn with_head(
        entry: HistoryEntry,
        sender: ActorId,
        audience: Audience,
        context: EventContext,
        timestamp: DateTime<Utc>,
    ) -> Self {
        let recipients = match audience {
            Audience::Everybody => entry.recipients(),
            Audience::Only(only) => Recipients::only(only),
        };
        Self { entry, sender, recipients, context, timestamp }
    }

    /// The envelope it came in, delivered again from the history at the position `seq` (issue
    /// 223): its event (`HistoryEntry::event`), its context with the position, and its time. What
    /// is delivered of it is the channel's to stamp, as it stamps what it delivers live.
    pub fn envelope(&self, seq: Position) -> Envelope {
        Envelope {
            timestamp: self.timestamp,
            context: EventContext { position: Some(seq), ..self.context.clone() },
            event: self.entry.event(),
        }
    }

    /// The thread it happened in, the one its context names (issue 557); `None` if it happened in
    /// the whole channel (`HistoryEntry::is_of_thread`).
    pub fn thread(&self) -> Option<ThreadId> {
        self.entry.is_of_thread().then_some(self.context.thread_id)
    }

    /// Whether it carries a call `actor` invoked (`HistoryEntry::invoked_by`, issue 645), which
    /// they are given whole.
    fn is_invoked_by(&self, actor: ActorId) -> bool {
        matches!(actor, ActorId::User(person) if self.entry.invoked_by() == Some(person))
    }

    /// Whether its sender is one of the agents of `contexts`, whose context a reader may read
    /// (issue 630).
    fn of_context_in(&self, contexts: &BTreeSet<AgentId>) -> bool {
        matches!(self.sender, ActorId::Agent(agent) if contexts.contains(&agent))
    }

    /// Whether `reader` is given anything of the entry at the position `seq` (issue 417),
    /// `attended` being where the reader took part as a participant - where it was given what went
    /// to every participant (`Attendance`): the channel everything; a participant what it sent,
    /// and, if anything of it is published - or, sent by an agent whose context it may read, if
    /// anything is with its reasoning (`HistoryEntry::published_with_reasoning`, issue 630); or if
    /// it carries a call the reader invoked (`HistoryEntry::invoked_by`, issue 645) -, what
    /// went to it by name or what went to every participant of its kind while and where it was one
    /// (`Recipients::reaches`, issue 557); an outsider what was published to every participant.
    /// The one rule by which a history is read, a predicate over what a store keeps of the entry -
    /// its sender, its recipients, whether it is published, its position, its thread - and where
    /// the reader took part, so that a database answers it as a `WHERE`: the model gives it as a
    /// filter too (`Filter::seen_by`, issue 451), which decides the same.
    pub fn seen_by(&self, seq: Position, reader: &Reader, attended: &[Attended]) -> bool {
        match reader {
            Reader::Channel => true,
            Reader::Participant { actor, .. } if *actor == self.sender => true,
            Reader::Participant { actor, contexts, takes } => {
                let shown = match self.of_context_in(contexts) {
                    true => self.entry.is_published_with_reasoning(),
                    false => self.entry.is_published(),
                } || self.is_invoked_by(*actor);
                shown && self.recipients.reaches(*actor, *takes, seq, self.thread(), attended)
            }
            Reader::Outsider => self.entry.is_published() && self.recipients.watchers,
        }
    }

    /// What `reader` may see of the entry at the position `seq`, with `attended` as `seen_by` takes
    /// it: nothing unless it sees it; then the entry as it was recorded for its sender and the
    /// channel, with the call they invoked whole for the person whose call it carries
    /// (`HistoryEntry::published_to_invoker`, issue 645), with its reasoning that is the owner's
    /// for a participant that may read its sender's context
    /// (`HistoryEntry::published_with_reasoning`, issue 630), and as everybody
    /// was given it for anyone else (`HistoryEntry::published`), with what else was recorded of
    /// it - its context among it, which names its thread.
    pub fn as_seen_by(
        &self,
        seq: Position,
        reader: &Reader,
        attended: &[Attended],
    ) -> Option<Self> {
        if !self.seen_by(seq, reader, attended) {
            return None;
        }
        let entry = match reader {
            Reader::Channel => self.entry.clone(),
            Reader::Participant { actor, .. } if *actor == self.sender => self.entry.clone(),
            Reader::Participant { actor: ActorId::User(person), .. }
                if self.is_invoked_by(ActorId::User(*person)) =>
            {
                self.entry.published_to_invoker(*person)?
            }
            Reader::Participant { contexts, .. } if self.of_context_in(contexts) => {
                self.entry.published_with_reasoning()?
            }
            Reader::Participant { .. } | Reader::Outsider => self.entry.published()?,
        };
        Some(Self {
            entry,
            sender: self.sender,
            recipients: self.recipients.clone(),
            context: self.context.clone(),
            timestamp: self.timestamp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::{ActorEvent, EventId, Rejection, RequestReason, RetryTarget};
    use crate::agent::{AgentId, RetryRefused};
    use crate::approval::{ApprovalDecision, ApprovalStatus, ApprovalVerdict};
    use crate::channel::{ChannelId, ThreadOrigin};
    use crate::confidentiality::Classification;
    use crate::context::FrameRef;
    use crate::digest;
    use crate::digest::message_chain;
    use crate::history::testing::items_of;
    use crate::history::{History, EVERY_POSITION};
    use crate::inquiry::testing::{make_asked_approval, make_asked_questions};
    use crate::inquiry::{Answer, Inquiry, InquiryId};
    use crate::message::testing::{id, make_message};
    use crate::message::{Message, MessageRole};
    use crate::tool::testing::make_tool_call;
    use crate::turn::GivenUpReason;
    use crate::user::UserId;
    use crate::work::TurnId;

    /// Issue 557: what goes to every participant of a kind reaches an agent where it happened in
    /// its thread or in the whole channel, a user wherever it happened; what goes to someone by
    /// name reaches them wherever.
    #[test]
    fn an_agent_is_reached_in_its_thread_and_a_user_in_every_one() {
        let (here, elsewhere) = (ThreadId::new(), ThreadId::new());
        let in_here = BTreeSet::from([here]);
        let agent = ActorId::Agent(AgentId::new());
        let user = ActorId::User(UserId::new());
        let to_all = Recipients::participants(true);
        assert!(
            to_all.goes_to(agent, Takes::Threads, &in_here, Some(here)),
            "an agent, in its thread"
        );
        assert!(
            to_all.goes_to(agent, Takes::Threads, &in_here, None),
            "an agent, in the whole channel"
        );
        assert!(
            !to_all.goes_to(agent, Takes::Threads, &in_here, Some(elsewhere)),
            "an agent, not in another"
        );
        assert!(
            to_all.goes_to(user, Takes::Channel, &in_here, Some(elsewhere)),
            "a user, in every thread"
        );
        assert!(
            Recipients::only(vec![agent]).goes_to(agent, Takes::Threads, &in_here, Some(elsewhere)),
            "by name, wherever it happened"
        );
    }

    /// Issue 643: what goes to every participant reaches one as it takes in the channel, not as
    /// its id says: an agent's id that takes in the whole channel is given every thread, a user's
    /// that takes in its threads its own alone; what goes to the watchers reaches no hearer.
    #[test]
    fn a_participant_is_reached_as_it_takes_in_the_channel_not_by_its_kind() {
        let (here, elsewhere) = (ThreadId::new(), ThreadId::new());
        let in_here = BTreeSet::from([here]);
        let agent = ActorId::Agent(AgentId::new());
        let user = ActorId::User(UserId::new());
        let to_all = Recipients::participants(true);
        assert!(
            to_all.goes_to(agent, Takes::Channel, &in_here, Some(elsewhere)),
            "an agent's id taking in the whole channel, in every thread"
        );
        assert!(
            !to_all.goes_to(user, Takes::Threads, &in_here, Some(elsewhere)),
            "a user's id taking in its threads, not in another"
        );
        let to_watchers = Recipients::participants(false);
        assert!(
            !to_watchers.goes_to(user, Takes::Threads, &in_here, Some(here)),
            "no hearer, whatever its id"
        );
        assert!(
            to_watchers.goes_to(agent, Takes::Channel, &in_here, Some(here)),
            "every watcher, whatever its id"
        );
        let recorded = Recorded::new(
            HistoryEntry::Said { message: make_message(id(1)) },
            ActorId::System,
            Audience::Everybody,
            &EventContext { thread_id: elsewhere, ..context_in(ChannelId::new()) },
        );
        let attended = [Attended { thread: here, range: EVERY_POSITION }];
        let reads = |actor, takes| {
            recorded.seen_by(Position::START, &Reader::participant(actor, takes), &attended)
        };
        assert!(reads(agent, Takes::Channel), "a reader taking in the whole channel");
        assert!(!reads(user, Takes::Threads), "a reader taking in its threads");
    }

    /// Issue 602: an agent taking part in several threads is reached in each of them, and in no
    /// other.
    #[test]
    fn an_agent_is_reached_in_every_thread_it_takes_part_in() {
        let (here, there, elsewhere) = (ThreadId::new(), ThreadId::new(), ThreadId::new());
        let in_both = BTreeSet::from([here, there]);
        let agent = ActorId::Agent(AgentId::new());
        let to_all = Recipients::participants(true);
        assert!(to_all.goes_to(agent, Takes::Threads, &in_both, Some(here)), "in the one");
        assert!(to_all.goes_to(agent, Takes::Threads, &in_both, Some(there)), "in the other");
        assert!(
            !to_all.goes_to(agent, Takes::Threads, &in_both, Some(elsewhere)),
            "not in a third"
        );
    }

    /// Issue 557: a thread's delegate is given what goes to the watchers and happens in its thread
    /// or in the whole channel - what its recipient says, how its turns end -, nothing of another
    /// thread, and nothing that goes to the hearers alone.
    #[test]
    fn a_delegate_is_given_what_the_watchers_are_of_its_thread() {
        let (here, elsewhere) = (ThreadId::new(), ThreadId::new());
        let in_here = BTreeSet::from([here]);
        let delegate = ActorId::Delegate(here);
        let to_watchers = Recipients::participants(false);
        let given = |recipients: &Recipients, happened_in| {
            recipients.goes_to(delegate, Takes::Threads, &in_here, happened_in)
        };
        assert!(given(&to_watchers, Some(here)), "in its thread");
        assert!(given(&to_watchers, None), "in the whole channel");
        assert!(!given(&to_watchers, Some(elsewhere)), "not in another thread");
        let to_hearers = Recipients { watchers: false, ..Recipients::participants(true) };
        assert!(!given(&to_hearers, Some(here)), "not what goes to the hearers alone");
    }

    /// Issue 417: a reader is given an entry only if it went to them or
    /// they sent it - an outsider what went to everybody, the channel
    /// everything -, in full only if they sent it.
    #[test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    fn a_reader_is_given_what_went_to_them_and_what_they_sent_in_full() {
        use crate::operation::CallVisibility;
        use crate::tool::ToolCall;
        let context = context_in(ChannelId::new());
        // Each reader taking part all along, in the line the entries are made in.
        let all = &[Attended { thread: context.thread_id, range: EVERY_POSITION }];
        let agent = ActorId::Agent(AgentId::new());
        let other = ActorId::Agent(AgentId::new());
        let user = ActorId::User(UserId::new());
        let approver = ActorId::Approver(Default::default());
        let hidden = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            visibility: CallVisibility::HIDDEN,
            ..make_tool_call("look")
        };
        let answer = Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            content: Some("found it".to_string()),
            tool_calls: vec![hidden],
            turn_id: Some(TurnId::new()),
            ..make_message(id(1))
        }
        .produced_from_context(None, digest::frame(&FrameRef::default()));
        let said = Recorded::new(
            HistoryEntry::Said { message: answer },
            agent,
            Audience::Everybody,
            &context,
        );
        let calls = |seen: Option<Recorded>| {
            seen.as_ref()
                .and_then(|seen| seen.entry.said())
                .map(|m| (m.tool_calls.len(), m.content.clone()))
        };

        assert_eq!(
            calls(said.as_seen_by(
                Position::START,
                &Reader::participant(agent, Takes::Threads),
                all
            )),
            Some((1, Some("found it".to_string()))),
            "its sender, in full"
        );
        assert!(
            said.as_seen_by(Position::START, &Reader::participant(agent, Takes::Threads), all)
                .and_then(|seen| seen.entry.context().map(|_| ()))
                .is_some(),
            "with what it was produced from"
        );
        for reader in [
            Reader::participant(user, Takes::Channel),
            Reader::participant(other, Takes::Threads),
            Reader::Outsider,
        ] {
            let seen = said.as_seen_by(Position::START, &reader, all);
            assert_eq!(
                calls(seen.clone()),
                Some((0, Some("found it".to_string()))),
                "{reader:?}: as it was published"
            );
            assert!(
                seen.and_then(|seen| seen.entry.context().map(|_| ())).is_none(),
                "{reader:?}: without what it was produced from"
            );
        }
        assert!(
            said.as_seen_by(Position::START, &Reader::participant(approver, Takes::Threads), all)
                .is_none(),
            "it concerns no approver"
        );
        assert_eq!(
            calls(said.as_seen_by(Position::START, &Reader::Channel, all)),
            Some((1, Some("found it".to_string()))),
            "the channel, as it was recorded"
        );

        let step = Recorded::new(
            HistoryEntry::Said {
                message: Message { sender_id: agent, internal: true, ..make_message(id(2)) },
            },
            agent,
            Audience::Everybody,
            &context,
        );
        assert!(
            step.as_seen_by(Position::START, &Reader::participant(user, Takes::Channel), all)
                .is_some()
                && step
                    .as_seen_by(Position::START, &Reader::participant(other, Takes::Threads), all)
                    .is_none(),
            "a step of a plan: the users', no other agent's"
        );
        let ended = Recorded::new(
            HistoryEntry::TurnFinished {
                turn_id: TurnId::new(),
                actor: agent,
                at: Utc::now(),
                deferred: false,
            },
            agent,
            Audience::Everybody,
            &context,
        );
        assert!(
            ended
                .as_seen_by(Position::START, &Reader::participant(agent, Takes::Threads), all)
                .is_some()
                && ended
                    .as_seen_by(Position::START, &Reader::participant(other, Takes::Threads), all)
                    .is_none(),
            "a turn's end: its own and the users'"
        );

        let to_one = Recorded::new(
            HistoryEntry::Said { message: make_message(id(3)) },
            ActorId::System,
            Audience::Only(vec![user]),
            &context,
        );
        assert!(
            to_one
                .as_seen_by(Position::START, &Reader::participant(user, Takes::Channel), all)
                .is_some(),
            "whom it went to"
        );
        assert!(
            to_one
                .as_seen_by(
                    Position::START,
                    &Reader::participant(ActorId::User(UserId::new()), Takes::Channel),
                    all
                )
                .is_none(),
            "no other user"
        );
        assert!(
            to_one.as_seen_by(Position::START, &Reader::Outsider, all).is_none(),
            "nor an outsider: it did not go to everybody"
        );
        let to_nobody = Recorded::new(
            HistoryEntry::Said { message: Message { sender_id: agent, ..make_message(id(4)) } },
            agent,
            Audience::Only(Vec::new()),
            &context,
        );
        assert!(
            to_nobody
                .as_seen_by(Position::START, &Reader::participant(agent, Takes::Threads), all)
                .is_some()
                && to_nobody
                    .as_seen_by(Position::START, &Reader::participant(user, Takes::Channel), all)
                    .is_none(),
            "to nobody: its sender alone"
        );
    }

    /// Issue 630: whoever may read an agent's context is given its entries as published with its
    /// reasoning that is the owner's, marked so - its hidden calls and what it was produced from
    /// left out -, also where nothing else of it is published, but only where it went; nobody
    /// else is given that reasoning.
    #[test]
    fn a_reader_of_an_agents_context_is_given_its_reasoning_besides_what_is_published() {
        use crate::confidentiality::Visibility;
        use crate::operation::CallVisibility;
        use crate::tool::ToolCall;
        let context = context_in(ChannelId::new());
        let all = &[Attended { thread: context.thread_id, range: EVERY_POSITION }];
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);
        let user = ActorId::User(UserId::new());
        let hidden = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            visibility: CallVisibility::HIDDEN,
            ..make_tool_call("recall")
        };
        let thinking = |content: Option<&str>| {
            Message {
                sender_id: agent,
                role: MessageRole::Assistant,
                content: content.map(str::to_string),
                reasoning: Some("weighing".to_string()),
                reasoning_visibility: Visibility::Owner,
                tool_calls: vec![hidden.clone()],
                turn_id: Some(TurnId::new()),
                ..make_message(id(1))
            }
            .produced_from_context(None, digest::frame(&FrameRef::default()))
        };
        let recorded = |content, audience| {
            let entry = HistoryEntry::Said { message: thinking(content) };
            Recorded::new(entry, agent, audience, &context)
        };
        let reader = Reader::Participant {
            actor: user,
            contexts: BTreeSet::from([agent_id]),
            takes: Takes::Channel,
        };
        let said = |seen: Option<Recorded>| seen.and_then(|seen| seen.entry.said().cloned());
        for content in [Some("found it"), None] {
            let item = recorded(content, Audience::Everybody);
            let seen = item.as_seen_by(Position::START, &reader, all);
            assert!(
                seen.as_ref().is_some_and(|seen| seen.entry.context().is_none()),
                "without what it was produced from"
            );
            let given = said(seen).expect("given to the reader of its context");
            assert_eq!(
                (given.reasoning.as_deref(), given.content.as_deref(), given.tool_calls.len()),
                (Some("weighing"), content, 0),
                "with its reasoning, without its hidden call"
            );
            assert_eq!(given.reasoning_visibility, Visibility::Owner, "marked as the owner's");
            for other in [Reader::participant(user, Takes::Channel), Reader::Outsider] {
                let given = said(item.as_seen_by(Position::START, &other, all));
                assert_eq!(
                    given.map(|given| given.reasoning),
                    content.map(|_| None),
                    "{other:?}: what is published alone"
                );
            }
        }
        let to_nobody = recorded(None, Audience::Only(Vec::new()));
        assert!(
            to_nobody.as_seen_by(Position::START, &reader, all).is_none(),
            "only where it went"
        );
    }

    /// Every event the history records, each with its sender - `agent` unless it is a user's, an
    /// approver's or the channel's -, about `user`.
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    fn recorded_events(agent: ActorId, user: ActorId) -> Vec<(ActorId, ActorEvent)> {
        use crate::approval::ApproverId;
        use crate::confidentiality::Visibility;
        use crate::operation::{CallVisibility, Invoker};
        use crate::session::SessionId;
        use crate::tool::ToolCall;
        let turn_id = TurnId::new();
        let heard = Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            content: Some("hello".to_string()),
            ..make_message(id(1))
        };
        let step = Message { internal: true, ..heard.clone() };
        let transcript = message_chain(None, &heard);
        let ActorId::Agent(agent_id) = agent else { panic!("{agent} is no agent") };
        let ActorId::User(person) = user else { panic!("{user} is no user") };
        let hidden = |name: &str, invoker| ToolCall {
            visibility: CallVisibility::HIDDEN,
            invoker,
            ..make_tool_call(name)
        };
        // Its reasoning and a call of its own its owner's, produced in a turn from what it saw.
        let thinking = Message {
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![hidden("recall", Invoker::Model)],
            turn_id: Some(turn_id),
            ..heard.clone()
        }
        .produced_from_context(Some(transcript), digest::frame(&FrameRef::default()));
        // A call the person asked for, which only they see whole.
        let called =
            Message { tool_calls: vec![hidden("run", Invoker::Person(person))], ..heard.clone() };
        let approver = ActorId::Approver(ApproverId::new());
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let approval = make_asked_approval(session, channel, agent_id);
        let decided = |status| ActorEvent::InquiryDecided {
            verdict: ApprovalVerdict::new(approval.id, agent_id),
            status,
        };
        let questions = |sensitive| {
            let mut asked = make_asked_questions(session, channel, agent_id, user);
            asked.asks.sensitive = sensitive;
            ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), to: None }
        };
        let by_agent = [
            ActorEvent::CompleteMessageGenerated(heard.clone()),
            ActorEvent::CompleteMessageGenerated(step),
            ActorEvent::CompleteMessageGenerated(thinking),
            ActorEvent::CompleteMessageGenerated(called),
            ActorEvent::MessageGiven { message: heard.clone() },
            ActorEvent::MessageWithdrawn { message: heard.id, at: Utc::now() },
            ActorEvent::ThreadOpened {
                thread: ThreadId::new(),
                origin: ThreadOrigin { thread: ThreadId::new(), message: heard.id },
            },
            ActorEvent::ThreadClosed { thread: ThreadId::new() },
            ActorEvent::ThreadDelegated {
                thread: ThreadId::new(),
                recipient: agent,
                recipient_name: "agent".to_string(),
            },
            ActorEvent::ContextCompacted { turn_id, from: transcript, to: transcript },
            ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: false },
            ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: true },
            ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left },
            ActorEvent::PlanStepStarted {
                turn_id,
                step_index: 0,
                total_steps: 1,
                description: "first".to_string(),
            },
            ActorEvent::CommandExecuted {
                command: "compact".to_string(),
                args: String::new(),
                output: "done".to_string(),
                to: None,
                turn_id: Some(turn_id),
            },
            ActorEvent::ActivityFinished {
                turn_id,
                activity: "compacting".to_string(),
                output: "done".to_string(),
            },
            ActorEvent::ParticipantJoined {
                participant: user,
                name: "user".to_string(),
                into_channel: false,
            },
            ActorEvent::ParticipantLeft {
                participant: user,
                name: "user".to_string(),
                until: Position::new(3),
                out_of_channel: false,
            },
            ActorEvent::MessageModified(heard.clone()),
            ActorEvent::MessageRevoked { message: heard.id, at: Utc::now() },
            ActorEvent::MessageReclassified {
                message: heard.id,
                classification: Classification::PUBLIC,
            },
            ActorEvent::CommandExecuted {
                command: "mark".to_string(),
                args: String::new(),
                output: "yours".to_string(),
                to: Some(user),
                turn_id: Some(turn_id),
            },
            ActorEvent::CommandExecuted {
                command: "agent wakeup".to_string(),
                args: String::new(),
                output: "woke".to_string(),
                to: None,
                turn_id: None,
            },
            ActorEvent::CommandFailed {
                command: "mark".to_string(),
                reason: "no".to_string(),
                to: user,
                turn_id: None,
            },
            ActorEvent::RetryAccepted { target: RetryTarget::Turn(turn_id) },
            ActorEvent::RetryRefused {
                target: RetryTarget::Turn(turn_id),
                reason: RetryRefused::NotLast,
            },
            ActorEvent::ChainCutOff {
                message: heard.id,
                max_agent_hops: 3,
                not_asked: vec![agent],
            },
            ActorEvent::ResponderUndecided { message: heard.id },
            ActorEvent::NotDrawnIn { message: heard.id, mentioned: vec![agent] },
            ActorEvent::EventRejected {
                rejected: "MessageModified".to_string(),
                message: Some(heard.id),
                reason: Rejection::Invalid,
            },
            ActorEvent::ResponseRequested { reason: RequestReason::Mentioned },
            ActorEvent::HistoryShared {
                participant: user,
                from: Position::new(3),
                by: agent,
                by_name: "agent".to_string(),
            },
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None },
            ActorEvent::InquiryWithdrawn { id: approval.id },
            questions(false),
            questions(true),
            ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to: None },
            ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to: Some(vec![user]) },
        ];
        let mut events: Vec<(ActorId, ActorEvent)> =
            by_agent.into_iter().map(|event| (agent, event)).collect();
        events.extend([
            (
                user,
                ActorEvent::CommandRequested {
                    command: "mark".to_string(),
                    args: "it".to_string(),
                    agent,
                },
            ),
            (
                user,
                ActorEvent::RetryRequested { target: RetryTarget::Turn(turn_id), author: agent },
            ),
            (
                user,
                ActorEvent::InquiryAnswered {
                    id: approval.id,
                    answer: Answer::Approval {
                        approved: true,
                        decision: ApprovalDecision {
                            by: user,
                            name: "user".to_string(),
                            by_rule: None,
                            at: Default::default(),
                        },
                    },
                },
            ),
            (
                approver,
                ActorEvent::EventRefused {
                    to: user,
                    refused: "InquiryAnswered".to_string(),
                    message: None,
                    reason: Rejection::Forbidden,
                },
            ),
            (
                approver,
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None },
            ),
            (approver, ActorEvent::InquiryClosed { id: approval.id, shown_to: None }),
            (
                approver,
                ActorEvent::InquiryPut {
                    inquiry: Inquiry::Approval(approval.clone()),
                    to: Some(user),
                },
            ),
            (
                ActorId::Delegate(ThreadId::new()),
                ActorEvent::GivenToRead { recipient: agent, message: heard.clone() },
            ),
            (approver, decided(ApprovalStatus::Approved)),
            (approver, decided(ApprovalStatus::Denied)),
            (approver, decided(ApprovalStatus::Timeout)),
            (approver, decided(ApprovalStatus::Unapprovable)),
            (ActorId::System, ActorEvent::ChannelFitted { channel: Classification::PUBLIC }),
        ]);
        events
    }

    /// Issues 417, 223: what the history records of an envelope goes to
    /// whom the envelope went to - one rule, read off the event and,
    /// resolved as it is recorded, off the entry.
    #[test]
    fn an_entry_goes_to_whom_its_envelope_went_to() {
        let (agent, user) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        for (sender, event) in recorded_events(agent, user) {
            let kind = event.kind();
            let envelope =
                Envelope::new(EventContext { sender_id: sender, ..EventContext::default() }, event);
            let recorded = Recorded::of(&envelope, ActorId::System, Audience::Everybody)
                .unwrap_or_else(|| panic!("{kind} is recorded"));
            assert!(
                !envelope.event.is_transient(),
                "{kind}: what is recorded is delivered from the history, never lost"
            );
            for participant in [
                user,
                agent,
                ActorId::Agent(AgentId::new()),
                ActorId::User(UserId::new()),
                ActorId::Approver(Default::default()),
            ] {
                let thread = envelope.context.thread_id;
                let taking_part_all_along = [Attended { thread, range: EVERY_POSITION }];
                // Either way it takes in the channel, whatever kind its id is (issue 643).
                for takes in [Takes::Channel, Takes::Threads] {
                    assert_eq!(
                        recorded.seen_by(
                            Position::START,
                            &Reader::participant(participant, takes),
                            &taking_part_all_along
                        ),
                        envelope.recipients().goes_to(
                            participant,
                            takes,
                            &BTreeSet::from([thread]),
                            envelope.thread()
                        ),
                        "{kind} of {sender} for {participant}, taking in {takes:?}"
                    );
                }
            }
        }
    }

    /// Issue 223: an envelope recorded comes back from the history as it
    /// came in - its event, its context with the position of its entry, its
    /// time -, with the security context the channel gives it; a turn's end
    /// without its answer, which the history holds before it.
    #[test]
    fn an_envelope_recorded_comes_back_as_it_came_in() {
        let (agent, user) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        let context = EventContext {
            sender_id: agent,
            sender_name: "agent".to_string(),
            correlation_id: EventId::new(),
            span_depth: 2,
            agent_hops: 1,
            initiator_id: user,
            ..EventContext::new(Default::default(), Default::default(), agent, "agent")
        };
        for (sender, event) in recorded_events(agent, user) {
            let kind = event.kind();
            let context = EventContext {
                sender_id: sender,
                position: Some(Position::new(4)),
                ..context.clone()
            };
            let envelope = Envelope::new(context, event);
            let recorded = Recorded::of(&envelope, ActorId::System, Audience::Everybody)
                .unwrap_or_else(|| panic!("{kind} is recorded"));
            let again = recorded.envelope(Position::new(7));
            assert_eq!(
                serde_json::to_value(&again.event).unwrap(),
                serde_json::to_value(&envelope.event).unwrap(),
                "{kind}: the event"
            );
            assert_eq!(
                (again.context.position, again.timestamp),
                (Some(Position::new(7)), envelope.timestamp),
                "{kind}: where its entry is, when it was sent"
            );
            assert_eq!(
                EventContext { position: None, ..again.context },
                EventContext { position: None, ..envelope.context.clone() },
                "{kind}: the context it came in"
            );
        }
        let answer =
            Message { sender_id: agent, turn_id: Some(TurnId::new()), ..make_message(id(1)) };
        let ended = Envelope::new(
            context.clone(),
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![answer],
                deferred: false,
            },
        );
        let again =
            Recorded::of(&ended, agent, Audience::Everybody).map(|r| r.envelope(Position::START));
        assert!(
            matches!(
                again.map(|e| e.event),
                Some(ActorEvent::TurnFinished { messages, .. }) if messages.is_empty()
            ),
            "without its answer"
        );
    }

    /// Issue 223: what is recorded to be delivered again is neither an item
    /// nor part of the conversation: a page shows none of it, and a turn
    /// given up is still the last thing.
    #[test]
    fn what_is_recorded_to_be_delivered_again_is_no_item() {
        let context = context_in(ChannelId::new());
        let (agent, user) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        let turn = TurnId::new();
        let mut history = History::default();
        history.record(
            &context,
            HistoryEntry::TurnGivenUp {
                turn_id: turn,
                actor: agent,
                reason: GivenUpReason::Left,
                at: Utc::now(),
            },
        );
        let delivered_alone: Vec<(ActorId, ActorEvent)> = recorded_events(agent, user)
            .into_iter()
            .filter(|(_, event)| {
                matches!(
                    event,
                    ActorEvent::CommandRequested { .. }
                        | ActorEvent::RetryRequested { .. }
                        | ActorEvent::InquiryPut { .. }
                        | ActorEvent::InquiryAnswered { .. }
                        | ActorEvent::InquiryDecided { .. }
                        | ActorEvent::InquiryWithdrawn { .. }
                        | ActorEvent::InquiryClosed { .. }
                )
            })
            .collect();
        assert_eq!(
            delivered_alone.len(),
            16,
            "the requests, approvals and questions: {:?}",
            delivered_alone.iter().map(|(_, event)| event.kind()).collect::<Vec<_>>()
        );
        for (sender, event) in delivered_alone {
            let envelope =
                Envelope::new(EventContext { sender_id: sender, ..context.clone() }, event);
            assert!(history
                .enter(Recorded::of(&envelope, sender, Audience::Everybody).expect("recorded")));
        }
        assert_eq!(items_of(&history).len(), 1, "the turn given up alone");
        assert_eq!(
            history.turn_given_up_last(agent, context.thread_id),
            Some((turn, GivenUpReason::Left)),
            "nothing of the conversation followed it"
        );
    }

    /// Issue 650: what the history answers of an entry the event it records answers alike, for
    /// every event the history records - whether it is an item, of a thread, of the conversation,
    /// the message it says or changes and how it folds into one, whose call it carries, what it
    /// was produced from, and what everybody, whoever may read its sender's context and the person
    /// whose call it carries see of it -, until the history records the event itself.
    #[test]
    fn an_entry_is_judged_as_the_event_it_records() {
        let (agent, user) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        let ActorId::User(person) = user else { unreachable!() };
        let json = |event: Option<ActorEvent>| serde_json::to_value(event).unwrap();
        for (sender, event) in recorded_events(agent, user) {
            let kind = event.kind();
            let context = EventContext { sender_id: sender, ..EventContext::default() };
            let entry = Envelope::new(context, event.clone()).entry().expect("recorded");
            assert_eq!(entry.is_item(), event.is_item(), "{kind}: an item");
            assert_eq!(entry.is_of_thread(), event.is_of_thread(), "{kind}: of a thread");
            assert_eq!(entry.is_conversation(), event.is_conversation(), "{kind}: conversation");
            assert_eq!(entry.said().map(|m| m.id), event.said().map(|m| m.id), "{kind}: said");
            assert_eq!(entry.changed(), event.changed(), "{kind}: what it changes");
            assert_eq!(entry.invoked_by(), event.invoked_by(), "{kind}: whose call");
            assert_eq!(entry.context(), event.produced_from(), "{kind}: produced from");
            let mut by_entry = make_message(id(1));
            let mut by_event = by_entry.clone();
            assert_eq!(
                (entry.fold_into(&mut by_entry), json(Some(ActorEvent::MessageModified(by_entry)))),
                (event.fold_into(&mut by_event), json(Some(ActorEvent::MessageModified(by_event)))),
                "{kind}: folded into a message"
            );
            assert_eq!(
                json(entry.published().map(|entry| entry.event())),
                json(event.clone().published()),
                "{kind}: published"
            );
            assert_eq!(
                json(entry.published_with_reasoning().map(|entry| entry.event())),
                json(event.published_with_reasoning()),
                "{kind}: with its reasoning"
            );
            assert_eq!(
                json(entry.published_to_invoker(person).map(|entry| entry.event())),
                json(event.published_to_invoker(person)),
                "{kind}: to whom invoked it"
            );
        }
    }
}
