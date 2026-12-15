//! What happened in a channel as it is recorded (issue 417, `Recorded`): the envelope it came in,
//! as the history records its event (issues 223, 650), whose word it was and whom it went to - as
//! a moderator decides it (`Audience`), resolved as it is recorded (`Recipients`) -; and what a
//! reader is given of it (`Recorded::seen_by`, `Recorded::as_seen_by`).

use super::{Attended, Reader, Takes, EVERY_POSITION};
use crate::actor::{ActorEvent, ActorId, Envelope, EventContext};
use crate::chain::Position;
use crate::channel::ThreadId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Not;

/// What happened in a channel, recorded (issues 417, 650): the envelope it came in, its event as
/// the history records it (`ActorEvent::as_recorded`) and its head without a position, which is
/// the chain's - what it is delivered again as from the history (`envelope`, issue 223) -; the
/// actor whose word it is - the system for what the channel says itself, also for a request to
/// respond, whose head is that of what it asks about -; and whom it went to, resolved as it was
/// recorded into what a store filters by (`Recipients`). The chain's entry of a `History`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recorded {
    pub envelope: Envelope,
    pub sender: ActorId,
    pub recipients: Recipients,
}

/// Whom something in a channel goes to, as a moderator decides it (issues
/// 417, 418).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// Everyone it goes to, by the rule every channel delivers by
    /// (`Envelope::recipients`).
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
    /// What a channel records of `envelope` (issue 223): its event as the history records it
    /// (`ActorEvent::as_recorded`), sent by `sender` - the system for a request to respond, else
    /// the envelope's sender - to `audience`, with the envelope's head and time; `None` if nothing
    /// of it is recorded.
    pub fn of(envelope: &Envelope, sender: ActorId, audience: Audience) -> Option<Self> {
        let context = EventContext { position: None, ..envelope.context.clone() };
        let event = envelope.event.as_recorded()?;
        let envelope = Envelope { timestamp: envelope.timestamp, context, event };
        Some(Self::in_envelope(envelope, sender, audience))
    }

    pub(super) fn in_envelope(envelope: Envelope, sender: ActorId, audience: Audience) -> Self {
        let recipients = match audience {
            Audience::Everybody => envelope.recipients(),
            Audience::Only(only) => Recipients::only(only),
        };
        Self { envelope, sender, recipients }
    }

    /// The envelope it came in, delivered again from the history at the position `seq` (issue
    /// 223): with the position, as recorded otherwise. What is delivered of it is the channel's to
    /// stamp, as it stamps what it delivers live.
    pub fn delivered_at(&self, seq: Position) -> Envelope {
        let context = EventContext { position: Some(seq), ..self.envelope.context.clone() };
        Envelope { context, ..self.envelope.clone() }
    }

    /// What it records happening (`Envelope::event`).
    pub fn event(&self) -> &ActorEvent {
        &self.envelope.event
    }

    /// The thread it happened in, the one its head names (issue 557); `None` if it happened in the
    /// whole channel (`Envelope::thread`).
    pub fn thread(&self) -> Option<ThreadId> {
        self.envelope.thread()
    }

    /// Whether it ends a turn of `actor`, finished or given up: whose turn it was its head says.
    pub fn ends_turn_of(&self, actor: ActorId) -> bool {
        matches!(self.event(), ActorEvent::TurnFinished { .. } | ActorEvent::TurnGivenUp { .. })
            && self.envelope.context.sender_id == actor
    }

    /// Whether it carries a call `actor` invoked (`ActorEvent::invoked_by`, issue 645), which they
    /// are given whole.
    fn is_invoked_by(&self, actor: ActorId) -> bool {
        matches!(actor, ActorId::User(person) if self.event().invoked_by() == Some(person))
    }

    /// Whether `reader` is given anything of it at the position `seq` (issue 417), `attended` being
    /// where the reader took part as a participant - where it was given what went to every
    /// participant (`Attendance`): its sender and the channel everything; anyone else what is
    /// shown as far as they see into what its sender sent (`Reader::visibility_of`,
    /// `ActorEvent::visibility`, issues 630, 651), or what carries a call they invoked
    /// (`ActorEvent::invoked_by`, issue 645) - a participant what went to it by name or what went
    /// to every participant of its kind while and where it was one (`Recipients::reaches`, issue
    /// 557), an outsider what went to every participant. The one rule by which a history is read,
    /// a predicate over what a store keeps of it - its sender, its recipients, how far it is seen,
    /// whose call it carries, its position, its thread - and where the reader took part, so that a
    /// database answers it as a `WHERE`: the model gives it as a filter too (`Filter::seen_by`,
    /// issue 451), which decides the same.
    pub fn seen_by(&self, seq: Position, reader: &Reader, attended: &[Attended]) -> bool {
        let Some(visibility) = reader.visibility_of(self.sender) else { return true };
        let shown = self.event().visibility().is_some_and(|seen| seen.shown_to(visibility))
            || self.is_invoked_by(reader.actor());
        let reaching = match reader {
            Reader::Participant { actor, takes, .. } => {
                self.recipients.reaches(*actor, *takes, seq, self.thread(), attended)
            }
            Reader::Outsider => self.recipients.watchers,
            Reader::Channel => true,
        };
        shown && reaching
    }

    /// What `reader` may see of it at the position `seq`, with `attended` as `seen_by` takes it:
    /// nothing unless it sees it; then its envelope as it was recorded for its sender and the
    /// channel, and for anyone else as they are given it, seeing as far as they see into what its
    /// sender sent (`Reader::visibility_of`, `Envelope::as_seen_by`, issue 651), with what else
    /// was recorded of it.
    pub fn as_seen_by(
        &self,
        seq: Position,
        reader: &Reader,
        attended: &[Attended],
    ) -> Option<Self> {
        if !self.seen_by(seq, reader, attended) {
            return None;
        }
        let envelope = match reader.visibility_of(self.sender) {
            None => self.envelope.clone(),
            Some(visibility) => self.envelope.as_seen_by(reader.actor(), visibility)?,
        };
        Some(Self { envelope, sender: self.sender, recipients: self.recipients.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::{ActorEvent, EventId};
    use crate::agent::AgentId;
    use crate::channel::ChannelId;
    use crate::context::FrameRef;
    use crate::digest;
    use crate::history::testing::{items_of, recorded_context, recorded_events};
    use crate::history::{History, EVERY_POSITION};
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
            ActorEvent::CompleteMessageGenerated(make_message(id(1))),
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
            ActorEvent::CompleteMessageGenerated(answer),
            agent,
            Audience::Everybody,
            &context,
        );
        let calls = |seen: Option<Recorded>| {
            seen.as_ref()
                .and_then(|seen| seen.event().said())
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
                .and_then(|seen| seen.event().produced_from().map(|_| ()))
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
                seen.and_then(|seen| seen.event().produced_from().map(|_| ())).is_none(),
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
            ActorEvent::CompleteMessageGenerated(Message {
                sender_id: agent,
                internal: true,
                ..make_message(id(2))
            }),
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
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: Vec::new(),
                deferred: false,
            },
            agent,
            Audience::Everybody,
            &EventContext { sender_id: agent, ..context.clone() },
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
            ActorEvent::CompleteMessageGenerated(make_message(id(3))),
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
            ActorEvent::CompleteMessageGenerated(Message {
                sender_id: agent,
                ..make_message(id(4))
            }),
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
            let said = ActorEvent::CompleteMessageGenerated(thinking(content));
            Recorded::new(said, agent, audience, &context)
        };
        let reader = Reader::Participant {
            actor: user,
            contexts: BTreeSet::from([agent_id]),
            takes: Takes::Channel,
        };
        let said = |seen: Option<Recorded>| seen.and_then(|seen| seen.event().said().cloned());
        for content in [Some("found it"), None] {
            let item = recorded(content, Audience::Everybody);
            let seen = item.as_seen_by(Position::START, &reader, all);
            assert!(
                seen.as_ref().is_some_and(|seen| seen.event().produced_from().is_none()),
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

    /// Issue 651: what a reader is given of an entry is decided by one rule, how far they see
    /// into what its sender sent - a person who invoked a call of it and may read its sender's
    /// context is given both their call whole and the owner's reasoning, a reader of the context
    /// that reasoning also of a message that carries another's call, and a change of a message,
    /// and one given to read, as they see the message.
    #[test]
    fn a_reader_is_given_all_they_see_of_an_entry_by_one_rule() {
        use crate::confidentiality::Visibility;
        use crate::operation::{CallVisibility, Invoker};
        use crate::tool::ToolCall;
        let context = context_in(ChannelId::new());
        let all = &[Attended { thread: context.thread_id, range: EVERY_POSITION }];
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);
        let (alice, bob) = (UserId::new(), UserId::new());
        let message = Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            content: None,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![ToolCall {
                id: Some("1".to_string()),
                visibility: CallVisibility::HIDDEN,
                invoker: Invoker::Person(alice),
                ..make_tool_call("recall")
            }],
            ..make_message(id(1))
        };
        let reading = |person, contexts| Reader::Participant {
            actor: ActorId::User(person),
            contexts,
            takes: Takes::Channel,
        };
        let given = |event: ActorEvent, reader: &Reader| {
            let item = Recorded::new(event, agent, Audience::Everybody, &context);
            item.as_seen_by(Position::START, reader, all)
                .and_then(|seen| seen.event().messages().first().map(|m| (*m).clone()))
                .map(|m| (m.reasoning.is_some(), m.tool_calls.len()))
        };
        for event in [
            ActorEvent::CompleteMessageGenerated(message.clone()),
            ActorEvent::MessageModified(message.clone()),
        ] {
            let kind = event.kind();
            let of_context = BTreeSet::from([agent_id]);
            assert_eq!(
                given(event.clone(), &reading(alice, of_context.clone())),
                Some((true, 1)),
                "{kind}: her call and the owner's reasoning"
            );
            assert_eq!(
                given(event.clone(), &reading(alice, BTreeSet::new())),
                Some((false, 1)),
                "{kind}: her call alone"
            );
            assert_eq!(
                given(event.clone(), &reading(bob, of_context)),
                Some((true, 0)),
                "{kind}: the owner's reasoning, not her call"
            );
            assert_eq!(given(event, &reading(bob, BTreeSet::new())), None, "{kind}: nothing");
        }
        // A message given to read, sent by a delegate, which no reader reads the context of.
        let given_to_read = ActorEvent::GivenToRead { recipient: agent, message: message.clone() };
        let item = Recorded::new(
            given_to_read,
            ActorId::Delegate(context.thread_id),
            Audience::Everybody,
            &context,
        );
        let calls = |person| {
            item.as_seen_by(Position::START, &reading(person, BTreeSet::new()), all).map(|seen| {
                match seen.event() {
                    ActorEvent::GivenToRead { message, .. } => message.tool_calls.len(),
                    other => panic!("given to read, not {other:?}"),
                }
            })
        };
        assert_eq!(calls(alice), Some(1), "given to read: her call");
        assert_eq!(calls(bob), None, "given to read: nothing of it for him");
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
            let again = recorded.delivered_at(Position::new(7));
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
        let again = Recorded::of(&ended, agent, Audience::Everybody)
            .map(|r| r.delivered_at(Position::START));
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
            &EventContext { sender_id: agent, ..context.clone() },
            ActorEvent::TurnGivenUp { turn_id: turn, reason: GivenUpReason::Left },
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

    /// What a history keeps of a message said: what it was produced from, and in which turn, for
    /// one its sender produced alone - also as it is stored and loaded again.
    #[test]
    fn a_history_keeps_what_its_messages_were_produced_from() {
        let context = context_in(ChannelId::new());
        let transcript = Some(digest::message_chain(None, &make_message(id(9))));
        let frame = digest::frame(&FrameRef::default());
        let turn = TurnId::new();
        let mut history = History::default();
        history.extend(&context, vec![make_message(id(1))]);
        history.push(
            &context,
            Message { turn_id: Some(turn), ..make_message(id(2)) }
                .produced_from_context(transcript, frame),
        );

        let loaded: History =
            serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap();
        let entries: Vec<_> = loaded.entries().collect();
        assert_eq!(entries[0].entry.event().produced_from(), None, "said by someone else");
        assert_eq!(
            entries[1].entry.event().produced_from(),
            Some((transcript, frame, turn)),
            "with the turn it was produced in"
        );
        assert_eq!(
            recorded_context(&loaded, id(2)),
            Some((transcript, frame, turn)),
            "found by its message"
        );
        assert_eq!(recorded_context(&loaded, id(1)), None);
        assert_eq!(loaded.digest(), history.digest());
    }
}
