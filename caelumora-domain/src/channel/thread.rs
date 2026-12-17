//! The threads of a channel (issue 557): the conversations within it, each named by its
//! `ThreadId`, the channel's own line among them.

use super::ChannelId;
use crate::actor::ActorId;
use crate::agent::AgentId;
use crate::chain::Position;
use crate::message::{Message, MessageId};
use crate::prompt_catalogue::KERNEL;
use crate::work::TurnId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

define_id!(ThreadId);

impl ThreadId {
    /// The thread of `channel`'s own line, its id derived from the channel's: what every event
    /// made for the channel happens in, unless it was made for another thread.
    pub fn line(channel: ChannelId) -> Self {
        Self(channel.0)
    }

    /// The thread a participant of `channel` counts as joined in, of the threads `taking_part` it
    /// takes part in (issue 602): the line if it takes part there, else the first. Where it joined
    /// the channel - its line, or the thread it founded -, but for one that founded a thread and
    /// was taken into the line since, or let go from where it joined: which thread an actor joined
    /// in first, nothing keeps but its attendance. Where what a newcomer was given is recorded,
    /// with its join of the channel, and its leave of the channel.
    pub fn joined_in(channel: ChannelId, taking_part: &BTreeSet<ThreadId>) -> Self {
        let line = Self::line(channel);
        match taking_part.contains(&line) {
            true => line,
            false => taking_part.first().copied().unwrap_or(line),
        }
    }
}

/// Where a thread hangs: a message of another thread of the same channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadOrigin {
    pub thread: ThreadId,
    pub message: MessageId,
}

/// How a thread was opened: where it hangs, who opened it, whether who takes part in it may grow,
/// and the agents it owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opening {
    pub origin: ThreadOrigin,
    pub by: ActorId,
    pub circle: Circle,
    /// The agents it was founded with, made for it alone (issue 598), which end with it: let go
    /// and deleted as it is closed (`procedure::thread::Close`). None unless its opener asked
    /// (`ThreadSpec`).
    pub owned: Vec<AgentId>,
}

impl Opening {
    /// Requires that a brief delegated into the thread is given from `from`, the thread it was
    /// opened at (issue 690): what comes of a brief is given back there. Asked ahead alone: where a
    /// thread was opened never changes.
    ///
    /// # Errors
    /// `NotWhereOpened` for another `from`.
    pub fn require_given_from(&self, from: ThreadId) -> Result<(), NotWhereOpened> {
        if self.origin.thread == from {
            Ok(())
        } else {
            Err(NotWhereOpened)
        }
    }
}

/// What `Opening::require_given_from` refuses (issue 690): a brief given from another thread than
/// the one the thread delegated into was opened at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a thread is given briefs only from the thread it was opened at")]
pub struct NotWhereOpened;

/// Whether who takes part in a thread may grow (issues 557, 602), fixed as it is opened: the one
/// thing that tells an open thread from a closed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Circle {
    /// Whoever says something in it, and whom something said in it mentions, take part in it from
    /// then on; so does the author of the message it hangs at, from its opening on.
    Open,
    /// Those it was opened with take part in it, and nobody else: nobody outside says anything in
    /// it, and nobody is taken into it - a thread delegated into, a sub-agent's (issue 558).
    Closed,
}

/// A thread of a channel, as the channel keeps it (`ChannelState::threads`): what it builds the
/// thread from as it starts, whether it was closed, and what its delegate carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadState {
    /// How it was opened; `None` for the channel's line, which hangs nowhere and is there from the
    /// channel's start.
    pub opening: Option<Opening>,
    /// Whether it was closed for good: nothing more is said in it. The line never is.
    pub closed: bool,
    /// What was delegated into it, if anything was (issue 557): kept, its briefs answered or not,
    /// until the thread is closed.
    pub delegation: Option<Delegation>,
}

impl ThreadState {
    /// The state of a channel's line.
    pub const LINE: ThreadState = ThreadState { opening: None, closed: false, delegation: None };

    /// Whether `giver` may delegate into it to `recipient`: it is delegated into by them, or not
    /// yet at all - a thread has one delegation, which brings back to its giver what its
    /// recipient made of it.
    pub fn delegates_alike(&self, giver: ActorId, recipient: ActorId) -> bool {
        self.delegation
            .as_ref()
            .is_none_or(|held| (held.giver, held.recipient) == (giver, recipient))
    }

    /// Takes `delegation` in: as its delegation if it has none (`Delegated::Begun`), or its briefs
    /// behind those of the delegation held (`Delegated::Queued`) - its giver's word on what came of
    /// the last one given so (issue 598) -, the turn that gave them its last brief's
    /// (`Delegation::briefed_in`). Nothing is taken (`Delegated::Refused`) if it is delegated
    /// otherwise (`delegates_alike`), its delegation was let go, or the turn that gives them gave
    /// its last brief already (`Delegation::require_one_brief_per_turn`, asked again here as the
    /// channel records the briefs).
    pub fn delegate(&mut self, delegation: Delegation) -> Delegated {
        if !self.delegates_alike(delegation.giver, delegation.recipient) {
            return Delegated::Refused;
        }
        match &mut self.delegation {
            Some(held) if held.is_let_go() => Delegated::Refused,
            Some(held) if held.require_one_brief_per_turn(delegation.briefed_in).is_err() => {
                Delegated::Refused
            }
            Some(held) => {
                held.briefs.extend(delegation.briefs);
                held.word = Word::NotDue;
                held.briefed_in = delegation.briefed_in;
                Delegated::Queued
            }
            None => {
                self.delegation = Some(delegation);
                Delegated::Begun
            }
        }
    }

    /// Whether its delegation is to an agent it owns (issue 598, `Opening::owned`): one its giver's
    /// word lets go, since closing the thread then ends the agent too.
    pub(crate) fn owns_its_recipient(&self) -> bool {
        let recipient = self.delegation.as_ref().and_then(|held| held.recipient.as_agent_id());
        let owned = self.opening.as_ref().map(|opening| opening.owned.as_slice());
        recipient.zip(owned).is_some_and(|(recipient, owned)| owned.contains(&recipient))
    }
}

/// What was delegated into a thread (issue 557): who gives, who works on it, the root of the chain
/// that delegated - what both directions carry as their initiator -, the briefs, the first the one
/// open, the giver's word on what came of the last (issue 598, `Word`), and the turn that gave the
/// last (issue 616, `briefed_in`). The thread's delegate carries it out; the channel alone writes
/// it, by the controller of its state, following what the delegate gives as the channel records it
/// (`follow`), its recipient's turn ending with its answer deferred (`follow_deferred`, issue 591),
/// and what the giver does with what came back (`follow_read`, `follow_turn_end`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delegation {
    pub giver: ActorId,
    pub recipient: ActorId,
    pub initiator: ActorId,
    pub briefs: VecDeque<Brief>,
    /// Its giver's word on what came of the last brief (issue 598).
    pub word: Word,
    /// The giver's turn that gave its last brief, if a turn gave it - a person's brief none -, kept
    /// once the brief is answered: what a further brief is asked against
    /// (`require_one_brief_per_turn`, issue 616).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefed_in: Option<TurnId>,
}

/// What `Delegation::require_one_brief_per_turn` refuses (issue 616): a brief from the giver's
/// turn that gave the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the turn gave the thread its last brief already")]
pub struct BriefedInTurn;

/// What a thread took of a delegation (`ThreadState::delegate`, issue 621).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delegated {
    /// It began the thread's delegation: to whom the thread is delegated is fixed from here on.
    Begun,
    /// Its briefs wait behind those of the delegation the thread holds.
    Queued,
    /// Nothing: the thread is delegated otherwise, its delegation was let go, or the turn that
    /// gives the briefs gave its last brief already.
    Refused,
}

/// A giver's word on what came of its delegation's last brief (issue 598): due once it is given
/// back with no brief open, and let go if it was none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Word {
    /// None is due: a brief is open, or the last brief's answer came with a further brief.
    NotDue,
    /// Due on `answer`, what came of the last brief, given back; `read` once the giver read it.
    Due { answer: MessageId, read: bool },
    /// It was none, or the giver left where the delegation was opened: let go, it takes no brief.
    LetGo,
}

/// A brief of a delegation: the message given to read - its sender the giver, its id its own -,
/// the message carrying the call that gave it, and where it stands.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Brief {
    pub message: Message,
    /// The message that carries the call that gave it, in the thread it was given from (issue
    /// 690): where it was given, which what is given back of it names
    /// (`GivenBack::calling_message`).
    pub calling_message: MessageId,
    pub stage: BriefStage,
}

/// What a thread's delegate gives back of a brief, where the thread was opened (issue 690): the
/// message carrying the call that gave the brief (`Brief::calling_message`), and what came of it -
/// so that whoever reads it knows which brief it tells of and how it ended, without reading its
/// words. A brief is told apart by that message and the thread delegated into, the delegate that
/// gives it back: one message of a model may carry the calls of two sub-agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenBack {
    pub calling_message: MessageId,
    pub outcome: Outcome,
}

/// What came of a brief, as its thread's delegate gives it back (issues 557, 591, 619, 690).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The turn answering it ended with an answer: its words.
    Answered,
    /// The turn answering it ended without an answer.
    Unanswered,
    /// The turn answering it was given up.
    GivenUp,
    /// It could not be given: the recipient could not be asked.
    NotAsked,
    /// The recipient left before it answered.
    Left,
    /// The turn answering it deferred its answer (issue 591): it follows, the brief stays open.
    Deferred,
}

impl Outcome {
    /// The key of the text of the prompt catalogue that tells it: `kernel.delegation_<kind>`, its
    /// kind as it is stored; none for an answer, which its own words tell.
    pub fn told_key(self) -> Option<String> {
        let kind = match self {
            Outcome::Answered => return None,
            Outcome::Unanswered => "unanswered",
            Outcome::GivenUp => "given_up",
            Outcome::NotAsked => "not_asked",
            Outcome::Left => "left",
            Outcome::Deferred => "deferred",
        };
        Some(format!("{KERNEL}.delegation_{kind}"))
    }
}

/// Where a brief of a delegation stands (issues 557, 591).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefStage {
    /// Delegated, not given yet.
    Waiting,
    /// Given to its recipient at `at`.
    Given { at: Position },
    /// Given at `at`; the recipient's turn answering it ended with its answer deferred (issue 591,
    /// `deferred` of `TurnFinished`) - `told` once the giver was given back that it follows. What
    /// is given back after that is the answer.
    Deferred { at: Position, told: bool },
}

impl Brief {
    /// Whether `outcome` may be told of it now (issue 690): that its answer follows while its
    /// answer was deferred and its giver not told so yet - and nothing else then -, any other
    /// outcome else, so that what is given back of it says how it stands.
    pub fn may_tell(&self, outcome: Outcome) -> bool {
        let to_tell = matches!(self.stage, BriefStage::Deferred { told: false, .. });
        to_tell == (outcome == Outcome::Deferred)
    }

    /// Where it was given, if it was.
    pub fn given_at(&self) -> Option<Position> {
        match self.stage {
            BriefStage::Waiting => None,
            BriefStage::Given { at } | BriefStage::Deferred { at, .. } => Some(at),
        }
    }
}

impl Delegation {
    /// Whether giving `recipient` `message` to read gives the open brief: to the recipient, the
    /// brief as it was delegated, not given yet.
    pub fn gives_brief(&self, recipient: ActorId, message: &Message) -> bool {
        recipient == self.recipient
            && self.briefs.front().is_some_and(|open| {
                open.stage == BriefStage::Waiting
                    && (open.message.id, open.message.sender_id) == (message.id, message.sender_id)
                    && open.message.content == message.content
            })
    }

    /// Whether giving `recipient` `message` to read, as `back` tells of it, gives back what came
    /// of the open brief: to the giver, of the recipient - an answer once the brief was given,
    /// that the recipient could not be asked or left if it was not -, naming the open brief by the
    /// message carrying its call (issue 690), so that what is given back is known to be of it, and
    /// telling what may be told of it now (`Brief::may_tell`).
    pub fn gives_back(&self, recipient: ActorId, message: &Message, back: &GivenBack) -> bool {
        recipient == self.giver
            && message.sender_id == self.recipient
            && self.briefs.front().is_some_and(|open| {
                open.calling_message == back.calling_message && open.may_tell(back.outcome)
            })
    }

    /// Follows its delegate giving `recipient` `message` to read, as the channel records it at
    /// `at`: the open brief given there, where `back` is none; what came of it given back, where
    /// `back` tells of it, and the next brief open - or, if none is, the giver's word on it due
    /// (issue 598). What tells that the answer of the brief follows (`Outcome::Deferred`, issue
    /// 591) tells its giver so: the brief stays open, and no word is due. Whether it moved on.
    pub fn follow(
        &mut self,
        recipient: ActorId,
        message: &Message,
        back: Option<&GivenBack>,
        at: Position,
    ) -> bool {
        let Some(back) = back else {
            let gives = self.gives_brief(recipient, message);
            if let Some(open) = self.briefs.front_mut().filter(|_| gives) {
                open.stage = BriefStage::Given { at };
            }
            return gives;
        };
        if !self.gives_back(recipient, message, back) {
            false
        } else if back.outcome == Outcome::Deferred {
            if let Some(BriefStage::Deferred { told, .. }) =
                self.briefs.front_mut().map(|open| &mut open.stage)
            {
                *told = true;
            }
            true
        } else if self.briefs.pop_front().is_some() {
            if self.briefs.is_empty() {
                self.word = Word::Due { answer: message.id, read: false };
            }
            true
        } else {
            false
        }
    }

    /// Follows a turn of `ender` ending with its answer deferred, as the channel records it after
    /// what it recorded before (issue 591): the open brief deferred, if `ender` is its recipient
    /// and it was given. Whether it moved on.
    pub(crate) fn follow_deferred(&mut self, ender: ActorId) -> bool {
        if ender != self.recipient {
            return false;
        }
        let Some(open) = self.briefs.front_mut() else { return false };
        let BriefStage::Given { at } = open.stage else { return false };
        open.stage = BriefStage::Deferred { at, told: false };
        true
    }

    /// Whether it was let go (issue 598): it takes no brief.
    pub fn is_let_go(&self) -> bool {
        self.word == Word::LetGo
    }

    /// Requires that a brief is not given by `turn`, the giver's turn that gives it, if that turn
    /// gave the last brief (issue 616): what comes of a brief is given to read only between the
    /// giver's turns, so that a further brief from the same turn could only ask before the answer
    /// can come. A brief no turn gives - a person's - is never refused. Asked ahead and again as
    /// the channel records the brief (`ThreadState::delegate`).
    ///
    /// # Errors
    /// `BriefedInTurn` if `turn` gave the last brief.
    pub fn require_one_brief_per_turn(&self, turn: Option<TurnId>) -> Result<(), BriefedInTurn> {
        match turn {
            Some(turn) if self.briefed_in == Some(turn) => Err(BriefedInTurn),
            _ => Ok(()),
        }
    }

    /// Follows `reader` reading `message` (issue 598): the answer its giver's word is due on, read
    /// by the giver, once. Whether it moved on.
    pub(crate) fn follow_read(&mut self, reader: ActorId, message: MessageId) -> bool {
        let reads = reader == self.giver
            && matches!(self.word, Word::Due { answer, read: false } if answer == message);
        if reads {
            self.word = Word::Due { answer: message, read: true };
        }
        reads
    }

    /// Follows a turn of `ender` ending in the thread it was opened at, as the channel records it
    /// after what it recorded before (issue 598): let go if it is the giver's, ending once the
    /// giver read the answer its word was due on, with no brief given since - its word was none.
    /// Whether it was let go.
    pub(crate) fn follow_turn_end(&mut self, ender: ActorId) -> bool {
        let lets_go = ender == self.giver && matches!(self.word, Word::Due { read: true, .. });
        if lets_go {
            self.word = Word::LetGo;
        }
        lets_go
    }

    /// Follows `participant` leaving the thread it was opened at, alone or with the channel (issue
    /// 598): let go if it is the giver, to whom nothing comes back any more. Whether it was let go.
    pub(crate) fn follow_leave(&mut self, participant: ActorId) -> bool {
        let lets_go = participant == self.giver;
        if lets_go {
            self.word = Word::LetGo;
        }
        lets_go
    }

    /// Follows the channel refusing its delegate to give `recipient` `message` to read, as `back`
    /// tells of it: what came of the open brief, which cannot reach its giver - gone from where
    /// the thread was opened -, is dropped with the brief, and the next brief is open. A brief
    /// refused - `back` none - stays open: its delegate gives back that the recipient could not be
    /// asked. Whether it moved on.
    pub(crate) fn refused(
        &mut self,
        recipient: ActorId,
        message: &Message,
        back: Option<&GivenBack>,
    ) -> bool {
        back.is_some_and(|back| self.gives_back(recipient, message, back))
            && self.briefs.pop_front().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentId;
    use crate::confidentiality::Classification;
    use crate::message::testing::make_message;
    use crate::message::MessageRole;
    use crate::user::UserId;

    /// Issue 557: a delegation gives its open brief, once, to its recipient; then takes back what
    /// came of it, of its recipient to its giver, and opens the next brief - nothing else.
    #[test]
    fn a_delegation_follows_its_briefs_as_they_are_given_and_answered() {
        let giver = ActorId::User(UserId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let brief = |text: &str| Brief {
            message: Message {
                sender_id: giver,
                content: Some(text.to_string()),
                ..make_message(MessageId::new())
            },
            calling_message: MessageId::new(),
            stage: BriefStage::Waiting,
        };
        let (first, second) = (brief("first"), brief("second"));
        let briefs = VecDeque::from([first.clone(), second.clone()]);
        let mut delegation = Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs,
            word: Word::NotDue,
            briefed_in: None,
        };
        let answer = Message {
            sender_id: recipient,
            content: None,
            role: MessageRole::Assistant,
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };

        let back = GivenBack { calling_message: first.calling_message, outcome: Outcome::Answered };
        assert!(delegation.gives_back(giver, &answer, &back), "of the open brief, given or not");
        let of_second = GivenBack { calling_message: second.calling_message, ..back };
        assert!(!delegation.gives_back(giver, &answer, &of_second), "of the open brief alone");
        assert!(!delegation.gives_brief(recipient, &second.message), "the open brief first");
        assert!(!delegation.gives_brief(giver, &first.message), "to its recipient");
        let altered = Message { content: Some("other".to_string()), ..first.message.clone() };
        assert!(!delegation.gives_brief(recipient, &altered), "as it was delegated");
        assert!(delegation.gives_brief(recipient, &first.message));
        assert!(!delegation.follow(recipient, &first.message, Some(&back), Position::new(3)));
        delegation.follow(recipient, &first.message, None, Position::new(3));
        assert_eq!(delegation.briefs[0].given_at(), Some(Position::new(3)), "given there");
        assert!(!delegation.gives_brief(recipient, &first.message), "once");

        assert!(!delegation.gives_back(recipient, &answer, &back), "back to its giver");
        let anyones = Message { sender_id: giver, ..answer.clone() };
        assert!(!delegation.gives_back(giver, &anyones, &back), "of its recipient");
        assert!(!delegation.follow(giver, &answer, None, Position::new(5)), "telling of its brief");
        assert!(delegation.follow(giver, &answer, Some(&back), Position::new(5)));
        assert_eq!(delegation.briefs.len(), 1, "answered");
        assert!(delegation.gives_brief(recipient, &second.message), "and the next one open");

        delegation.refused(recipient, &second.message, None);
        assert_eq!(delegation.briefs.len(), 1, "a brief refused stays open, to be given back");
        let back = GivenBack { calling_message: second.calling_message, ..back };
        delegation.refused(giver, &answer, Some(&back));
        assert!(delegation.briefs.is_empty(), "what cannot reach its giver goes with its brief");
    }

    /// Issue 557: a thread takes the briefs of the one giver and recipient it is delegated by and
    /// to, behind those it holds, and no other's.
    #[test]
    fn a_thread_is_delegated_into_by_one_giver_to_one_recipient() {
        let giver = ActorId::User(UserId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let briefed = |giver, recipient| Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs: VecDeque::from([Brief {
                message: Message::new(Classification::CHANNEL_DEFAULT),
                calling_message: MessageId::new(),
                stage: BriefStage::Waiting,
            }]),
            word: Word::NotDue,
            briefed_in: None,
        };
        let mut thread = ThreadState { opening: None, closed: false, delegation: None };
        assert_eq!(thread.delegate(briefed(giver, recipient)), Delegated::Begun, "the first");
        assert_eq!(
            thread.delegate(briefed(giver, recipient)),
            Delegated::Queued,
            "the same giver, to the same recipient"
        );
        let other = ActorId::User(UserId::new());
        let refused = thread.delegate(briefed(other, recipient));
        assert_eq!(refused, Delegated::Refused, "not another giver");
        assert!(!thread.delegates_alike(giver, other), "nor to another recipient");
        assert_eq!(thread.delegation.map(|held| held.briefs.len()), Some(2), "behind each other");
    }

    /// Issue 616: a thread takes one brief of a turn - another from the turn that gave its last is
    /// refused, one of a later turn, or of none, waits behind it -, the answer to the last kept
    /// apart.
    #[test]
    fn a_thread_takes_one_brief_of_a_turn() {
        let giver = ActorId::Agent(AgentId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let briefed = |briefed_in| Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs: VecDeque::from([Brief {
                message: Message::new(Classification::CHANNEL_DEFAULT),
                calling_message: MessageId::new(),
                stage: BriefStage::Waiting,
            }]),
            word: Word::NotDue,
            briefed_in,
        };
        let (first, later) = (TurnId::new(), TurnId::new());
        let mut thread = ThreadState { opening: None, closed: false, delegation: None };
        assert_eq!(thread.delegate(briefed(Some(first))), Delegated::Begun, "the first");
        assert_eq!(thread.delegate(briefed(Some(first))), Delegated::Refused, "not again");
        assert_eq!(thread.delegate(briefed(Some(later))), Delegated::Queued, "a later turn's");
        assert_eq!(thread.delegate(briefed(None)), Delegated::Queued, "one no turn gives");
        assert_eq!(thread.delegate(briefed(None)), Delegated::Queued, "and another");
        let held = thread.delegation.expect("delegated");
        assert_eq!(held.briefs.len(), 4, "behind each other");
        let refused = held.require_one_brief_per_turn(Some(later));
        assert_eq!(refused, Ok(()), "the last given by none");
    }

    /// Issue 598: once what came of its last brief is given back, a delegation waits for its
    /// giver's word: read by the giver, a turn of the giver's ending after lets it go - not before
    /// the reading, not one of another, not once a brief came since; let go, it takes no brief;
    /// its giver leaving lets it go too.
    #[test]
    fn a_delegation_waits_for_its_givers_word_on_what_came_back() {
        let giver = ActorId::Agent(AgentId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let brief = || Brief {
            message: Message { sender_id: giver, content: None, ..make_message(MessageId::new()) },
            calling_message: MessageId::new(),
            stage: BriefStage::Waiting,
        };
        let delegated = |briefs: usize| Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs: (0..briefs).map(|_| brief()).collect(),
            word: Word::NotDue,
            briefed_in: None,
        };
        let answer = || Message {
            sender_id: recipient,
            content: None,
            role: MessageRole::Assistant,
            ..make_message(MessageId::new())
        };
        let at = Position::new;
        let of_open = |delegation: &Delegation| GivenBack {
            calling_message: delegation.briefs[0].calling_message,
            outcome: Outcome::Answered,
        };

        let mut two = delegated(2);
        let back = of_open(&two);
        two.follow(giver, &answer(), Some(&back), at(2));
        assert_eq!(two.word, Word::NotDue, "another brief open: no word due");

        let mut delegation = delegated(1);
        let back = answer();
        let told = of_open(&delegation);
        delegation.follow(giver, &back, Some(&told), at(4));
        let due = Word::Due { answer: back.id, read: false };
        assert_eq!(delegation.word, due, "its giver's word due");
        assert!(!delegation.follow_turn_end(giver), "not read yet");
        assert!(!delegation.follow_read(recipient, back.id), "read by another");
        assert!(!delegation.follow_read(giver, MessageId::new()), "another message");
        assert!(delegation.follow_read(giver, back.id), "read by its giver");
        assert!(!delegation.follow_read(giver, back.id), "once");
        assert!(!delegation.follow_turn_end(recipient), "a turn of another");
        assert!(delegation.follow_turn_end(giver), "its giver's turn after, without a word");
        assert!(delegation.is_let_go(), "let go");
        let mut thread = ThreadState { opening: None, closed: false, delegation: Some(delegation) };
        let refused = thread.delegate(delegated(1));
        assert_eq!(refused, Delegated::Refused, "let go, it takes no brief");

        let mut asked = delegated(1);
        let back = answer();
        let told = of_open(&asked);
        asked.follow(giver, &back, Some(&told), at(4));
        asked.follow_read(giver, back.id);
        let mut thread = ThreadState { opening: None, closed: false, delegation: Some(asked) };
        let queued = thread.delegate(delegated(1));
        assert_eq!(queued, Delegated::Queued, "a brief before the turn's end: its word");
        let held = thread.delegation.as_mut().expect("delegated");
        assert_eq!(held.word, Word::NotDue, "no word due any more");
        assert!(!held.follow_turn_end(giver), "and its turn's end lets nothing go");

        let mut left = delegated(0);
        assert!(!left.follow_leave(recipient), "another leaving");
        assert!(left.follow_leave(giver) && left.is_let_go(), "its giver leaving");
    }

    /// Issue 591: a brief given whose answer its recipient's turn deferred - not one of another -
    /// stays open as what is given back first tells its giver that the
    /// answer follows, and no word is due; what is given back next answers it.
    #[test]
    fn a_brief_whose_answer_was_deferred_is_answered_after_its_giver_was_told() {
        let giver = ActorId::Agent(AgentId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let brief = Brief {
            message: Message { sender_id: giver, content: None, ..make_message(MessageId::new()) },
            calling_message: MessageId::new(),
            stage: BriefStage::Waiting,
        };
        let briefs = VecDeque::from([brief.clone()]);
        let mut delegation = Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs,
            word: Word::NotDue,
            briefed_in: None,
        };
        let back =
            || Message { sender_id: recipient, content: None, ..make_message(MessageId::new()) };
        let at = Position::new;

        let of = |outcome| GivenBack { calling_message: brief.calling_message, outcome };
        assert!(!delegation.follow_deferred(recipient), "not given yet");
        delegation.follow(recipient, &brief.message, None, at(3));
        assert!(!delegation.follow_deferred(giver), "a turn of another");
        assert!(delegation.follow_deferred(recipient), "its recipient's");
        let deferred = BriefStage::Deferred { at: at(3), told: false };
        assert_eq!(delegation.briefs[0].stage, deferred, "deferred, given where it was");
        assert!(!delegation.follow_deferred(recipient), "once");

        let follows = of(Outcome::Deferred);
        assert!(delegation.follow(giver, &back(), Some(&follows), at(6)), "its giver told");
        assert_eq!(delegation.briefs[0].stage, BriefStage::Deferred { at: at(3), told: true });
        assert_eq!(delegation.word, Word::NotDue, "the brief open: no word due");
        assert_eq!(delegation.briefs[0].given_at(), Some(at(3)), "read on from where it was given");

        let answer = back();
        let answered = of(Outcome::Answered);
        assert!(delegation.follow(giver, &answer, Some(&answered), at(9)), "then the answer");
        assert!(delegation.briefs.is_empty(), "answered");
        assert_eq!(delegation.word, Word::Due { answer: answer.id, read: false }, "the word due");
    }

    /// Issue 690: what came of a brief is told by the kernel's text of it - an answer by its own
    /// words -, and written by its name.
    #[test]
    fn what_came_of_a_brief_is_told_by_its_text() {
        assert_eq!(Outcome::Answered.told_key(), None, "an answer by its words");
        let told = |outcome: Outcome| outcome.told_key();
        assert_eq!(told(Outcome::GivenUp).as_deref(), Some("kernel.delegation_given_up"));
        assert_eq!(told(Outcome::NotAsked).as_deref(), Some("kernel.delegation_not_asked"));
        assert_eq!(told(Outcome::Deferred).as_deref(), Some("kernel.delegation_deferred"));
        let back = GivenBack { calling_message: MessageId::new(), outcome: Outcome::NotAsked };
        let written = serde_json::to_value(back).expect("written");
        assert_eq!(written["outcome"], "not_asked", "by its name");
    }

    /// Issue 557: a channel's line is named by the channel alone - the same for the same channel,
    /// another for another.
    #[test]
    fn the_line_of_a_channel_is_named_by_the_channel() {
        let (one, other) = (ChannelId::new(), ChannelId::new());
        assert_eq!(ThreadId::line(one), ThreadId::line(one), "the same channel, the same line");
        assert_ne!(ThreadId::line(one), ThreadId::line(other), "another channel, another line");
    }
}
