//! What reaches an agent and how it takes it in (issues 196, 206, 222, 234), the same for both
//! kinds of agent - the `AgentActor` and the `ExternalAgentActor`: what others said, as it passes
//! the agent's perceive processors, a message modified or taken back since - into its transcript,
//! and where it stands in its channel's history into its state (issue 223); what it was offered is
//! its channel's history (issue 417). Its body's (`AgentBody::intake`).

use super::threads::{OwnChange, Threads};
use crate::message::{apply_stage_processors, PerceiveInProcessor};
#[cfg(test)]
use crate::testing::{agent_runtime, detached_actor_runtime, detached_participant};
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::envelope_span;
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::EventReceiver;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, Pick};
use caelumora_domain::agent::{AgentChannelState, HearsFrom};
#[cfg(test)]
use caelumora_domain::agent::{AgentId, HearsDuringTurn, Personality};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::message::Message;
use caelumora_domain::transcript::TranscriptEntry;
#[cfg(test)]
use caelumora_kernel::kernel::AgentRuntime;
use futures::future::BoxFuture;
use std::collections::BTreeSet;
use std::future::ready;
use std::mem;
use std::sync::Arc;
use tracing::{debug, trace, warn, Instrument};

/// What an agent's actor does with a change of a message its transcript did not take (issue 236;
/// `Intake::take_in`), given its runtime to read what lies beyond what its state holds (issue
/// 380).
pub(super) type HandOver = for<'a> fn(
    &'a dyn ActorRuntime,
    &'a mut AgentChannelState,
    TranscriptEntry,
) -> BoxFuture<'a, ()>;

/// Hands over nothing: what an agent run here does, which gives its transcript nowhere else.
fn hand_over_nothing<'a>(
    _: &'a dyn ActorRuntime,
    _: &'a mut AgentChannelState,
    _: TranscriptEntry,
) -> BoxFuture<'a, ()> {
    Box::pin(ready(()))
}

/// What reaches an agent and how it takes it in (issues 196, 222): perceived through its
/// processors, a change its transcript did not take handed over, what happens in a thread it does
/// not follow left out (`Threads`).
#[derive(Debug)]
pub(super) struct Intake {
    /// Who the agent is, and how its personality hears during a turn (issue 431) as it says now -
    /// and what `hand_over` is given, to read what lies beyond what its state holds (issue 380).
    runtime: Arc<dyn ActorRuntime>,
    /// What filters what reaches it (issue 196).
    perceive_in_processors: Vec<ComponentImpl<dyn PerceiveInProcessor>>,
    /// What it does with a change its transcript did not take: nothing for an agent run here,
    /// which gives its transcript nowhere else; a notice for an external one (issue 236).
    hand_over: HandOver,
    /// The threads it follows, as far as it has taken in.
    threads: Threads,
}

impl Intake {
    /// The intake of the agent of `runtime`, perceiving through `processors`, following the
    /// threads its runtime names now; it hands nothing over (`handing_over`).
    pub(super) fn new(
        runtime: Arc<dyn ActorRuntime>,
        processors: Vec<ComponentImpl<dyn PerceiveInProcessor>>,
    ) -> Self {
        let threads = Threads::new(Arc::clone(&runtime), runtime.threads());
        Self { runtime, perceive_in_processors: processors, hand_over: hand_over_nothing, threads }
    }

    /// This intake, handing a change its transcript did not take to `hand_over` (issue 236).
    pub(super) fn handing_over(self, hand_over: HandOver) -> Self {
        Self { hand_over, ..self }
    }

    /// Takes what others said, `heard`, into the agent's `state` (issues 196,
    /// 206, 224), the same for both kinds of agent and every way in: what it
    /// hears of it - `Message::as_heard` - as it passes its perceive
    /// processors, onto the branch of `thread` in its transcript. A failing
    /// stage is logged and leaves the transcript as it was: what was heard
    /// stays in the channel's history, and is not offered again.
    ///
    /// What is heard is never the agent's own: the channel delivers nothing
    /// back to its sender (`ChannelLoop::route_event_impl`), live or from its
    /// history, and every message an envelope carries is its sender's
    /// (`OriginEventSender`); what a delegate gives it to read is not heard but given.
    async fn perceive(&self, state: &mut AgentChannelState, thread: ThreadId, heard: Vec<Message>) {
        let Some(last) = heard.last() else {
            return;
        };
        state.last_message = Some(last.id);
        let offered = heard.iter().filter_map(Message::as_heard).collect();
        let perceived = match apply_stage_processors(&self.perceive_in_processors, offered).await {
            Ok(perceived) => perceived,
            Err(e) => {
                warn!("The perceive stage failed: {:#}", e);
                Vec::new()
            }
        };
        state.perceive(thread, perceived);
    }

    /// Takes in that a message of another reads as `modified` from now on
    /// (issue 234), the same for both kinds of agent - never its own, as
    /// nothing heard is (`perceive`): as the agent hears it -
    /// `Message::as_heard`, through its perceive processors, as everything
    /// heard - into its transcript, if the message is on a branch of it,
    /// as what its processors made of it under the message's id. Where nothing is left
    /// under it, or the stage fails, the message is taken back there: the
    /// version given before does not stand any more. Returns the change the
    /// transcript did not take, as the agent hears it - a modification of
    /// which nothing passed as taken back - or `None` if it took it.
    async fn take_in_modified(
        &self,
        state: &mut AgentChannelState,
        modified: Message,
    ) -> Option<TranscriptEntry> {
        let (id, at) = (modified.id, modified.timestamp);
        let perceived = match modified.as_heard() {
            None => None,
            Some(heard) => {
                match apply_stage_processors(&self.perceive_in_processors, vec![heard]).await {
                    Ok(perceived) => perceived.into_iter().find(|m| m.id == modified.id),
                    Err(e) => {
                        warn!("The perceive stage failed on a modified message: {:#}", e);
                        None
                    }
                }
            }
        };
        let taken = match &perceived {
            Some(perceived) => state.modify(perceived.clone()),
            None => state.record_change(TranscriptEntry::Revoked { message: id, at }),
        };
        if taken {
            return None;
        }
        Some(match perceived {
            Some(message) => TranscriptEntry::Modified { message },
            None => TranscriptEntry::Revoked { message: id, at },
        })
    }

    /// Takes in what an agent was told while it could not listen (issue 222), the same for both
    /// kinds of agent: `received`, and everything `rx` holds already behind it, in order. What was
    /// said, changed or noted is taken in as it comes (`take_in_said`). Of the requests to respond
    /// the last is returned - one answer to the conversation as it stands, in the authority of the
    /// last who asked - and the others are dropped, as is every other event but the requests to
    /// answer again (issue 234), which are returned in order, each to be answered. A command it is
    /// asked to carry out (issue 269) ends the batch: it is returned, and what follows it stays in
    /// `rx`, so that the actor carries it out where it came - after what was said before it, before
    /// what was said after - and then takes in the rest. Everything goes on the branch of the
    /// thread it happens in; what happens in a thread it does not follow it drops
    /// (`Threads::is_unfollowed`, issue 602). A request to respond or to answer again on another
    /// branch than the one of what was asked before it ends the batch too, and stays in `rx`,
    /// unheard: what a batch asks is of one branch (`ToAnswer`), the oldest request is answered
    /// first, and on each branch the last one. What happens in the thread of a turn that waits -
    /// the threads `waiting` (issue 602) - waits there too, passed over (`waits_with_turn`),
    /// but what settles that turn - a decision on an approval, answers to questions, another's
    /// leave - ends the batch: taken alone if it comes first, returned, and stopped at otherwise,
    /// so that it is taken in the order it came (`settles`). Its own leave of a thread is returned
    /// with the batch (`Threads::leaves`, issue 602): let go from the thread, it no longer answers
    /// what it was asked there (`Batch::take`). Where the agent stands in its channel's history is
    /// written into `state` with what it took in (issue 223), so that every store that follows
    /// stores both; when that happens is the actor's.
    pub(super) async fn take_in(
        &self,
        state: &mut AgentChannelState,
        received: Envelope,
        rx: &mut Box<dyn EventReceiver>,
        waiting: &BTreeSet<ThreadId>,
    ) -> TakenIn {
        let mut asked = ToAnswer::default();
        let mut left = BTreeSet::new();
        let mut next = Some(received);
        while let Some(event) = next {
            if self.threads.is_unfollowed(&event) {
                envelope_span(&event.context, event.event.kind()).in_scope(|| {
                    debug!("Dropped {}: of a thread it does not follow", event.describe());
                });
            } else if self.settles(&event, waiting) {
                // Taken alone: anything before it would have stopped at it (`between_turns`).
                debug_assert!(asked.is_empty() && left.is_empty(), "what settles comes alone");
                state.heard = rx.heard();
                return TakenIn::Settled(event);
            } else {
                if matches!(event.event, ActorEvent::CommandRequested { .. }) {
                    state.heard = rx.heard();
                    return TakenIn::Batch(BatchTaken { asked, command: Some(event), left });
                }
                left.extend(self.threads.leaves(self.threads.own_change(&event)));
                let span = envelope_span(&event.context, event.event.kind());
                let request = async {
                    debug!("Received {}", event.describe());
                    let event = self.take_in_said(state, event).await?;
                    match event.event {
                        ActorEvent::ResponseRequested { .. } => Some(event),
                        ActorEvent::RetryRequested { .. } => {
                            asked.retries.push(event);
                            None
                        }
                        _ => None,
                    }
                }
                .instrument(span)
                .await;
                asked.request = answered(asked.request.take(), request);
            }
            let branch = asked.thread();
            // What happens in a thread it does not follow is taken, to be dropped.
            let on_another_branch = |envelope: &Envelope| {
                matches!(
                    envelope.event,
                    ActorEvent::ResponseRequested { .. } | ActorEvent::RetryRequested { .. }
                ) && branch.is_some_and(|branch| envelope.context.thread_id != branch)
                    && !self.threads.is_unfollowed(envelope)
            };
            next = rx
                .try_recv_if(&|envelope| match self.between_turns(envelope, waiting) {
                    Pick::Take if on_another_branch(envelope) => Pick::Stop,
                    picked => picked,
                })
                .await;
        }
        state.heard = rx.heard();
        TakenIn::Batch(BatchTaken { asked, command: None, left })
    }

    /// What is done between turns, after the first event of a batch, with `envelope` while the
    /// turns in the threads `waiting` wait (issue 602): passed over if it waits for its thread's
    /// turn to end (`waits_with_turn`), stopped at if it settles that turn (`settles`), so that it
    /// is taken first in a batch of its own, and taken otherwise.
    fn between_turns(&self, envelope: &Envelope, waiting: &BTreeSet<ThreadId>) -> Pick {
        if self.settles(envelope, waiting) {
            Pick::Stop
        } else if self.waits_with_turn(envelope, waiting) {
            Pick::PassOver
        } else {
            Pick::Take
        }
    }

    /// Whether `envelope` settles the turn that waits in the thread it happens in, of the threads
    /// `waiting` (issue 602): a decision on an approval, the answers to questions or that they were
    /// declined (issue 165), or that someone else left there (issue 482) - what a turn waiting for
    /// a person waits for.
    fn settles(&self, envelope: &Envelope, waiting: &BTreeSet<ThreadId>) -> bool {
        waiting.contains(&envelope.context.thread_id)
            && match &envelope.event {
                ActorEvent::InquiryDecided { .. } | ActorEvent::InquiryAnswered { .. } => true,
                ActorEvent::ParticipantLeft { participant, .. } => {
                    *participant != self.runtime.actor_id()
                }
                _ => false,
            }
    }

    /// Whether `envelope` waits between turns for the turn that waits in its thread, of the
    /// threads `waiting`, to end (issue 602): whatever happens in that thread but what settles the
    /// turn - what is said, a request, a command, its own leave of the thread -, as it waits while
    /// a turn waits for a person: nothing may stand between a step's calls and their results, and
    /// no turn begins in a thread whose turn is under way.
    pub(super) fn waits_with_turn(
        &self,
        envelope: &Envelope,
        waiting: &BTreeSet<ThreadId>,
    ) -> bool {
        envelope.thread().is_some_and(|thread| waiting.contains(&thread))
            && !self.settles(envelope, waiting)
    }

    /// Drops the request to respond that is the very next event of the branch of `thread` in `rx`
    /// as a turn there in the authority of `initiator` ended (issue 567): nothing unheard of that
    /// branch lies ahead of it, so that the conversation stands as the turn answered it, and the
    /// turn answered the request with it - as one taken in during a turn is answered by it. What
    /// happens on another branch is passed over (issue 602). One in another authority waits for a
    /// turn in its own (issue 435). Writes where the agent stands into `state`, and does not store.
    pub(super) async fn drop_answered(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        initiator: ActorId,
        rx: &mut Box<dyn EventReceiver>,
    ) {
        let answered = |envelope: &Envelope| match envelope.event {
            _ if self.is_elsewhere(envelope, thread) => Pick::PassOver,
            ActorEvent::ResponseRequested { .. } if envelope.in_authority_of(initiator) => {
                Pick::Take
            }
            _ => Pick::Stop,
        };
        if let Some(request) = rx.try_recv_if(&answered).await {
            envelope_span(&request.context, request.event.kind()).in_scope(|| {
                debug!("Dropped {}: answered by the turn that just ended", request.describe());
            });
            state.heard = rx.heard();
        }
    }

    /// Takes in what `rx` holds already while the turn in `thread` is under way in `state` (issue
    /// 431), between
    /// two of its steps - before its model is called again, so that the call is given it: what
    /// others said, as `take_in` perceives it, and who joined or left. What its personality hears
    /// then, and what the turn may hear at all, is the model's to say (`HearsDuringTurn::pick`). A
    /// request to respond it takes is dropped: the turn answers it, its message heard. It takes up
    /// to the first event it may not take and leaves that event and everything behind it where they
    /// are, in order, for `take_in` to take after the turn - unless a request in the turn's own
    /// authority lies further on, which lets it hear what waited only for the authority it was said
    /// in (`HearsDuringTurn::pick_request`, issue 435): it takes that request ahead and then what
    /// came before it, passing over the requests of others, which wait for a turn in theirs.
    /// Returns whether it took in anything. What happens on another branch than the turn's it
    /// passes over (issue 602), for a turn there. Writes where the agent stands into `state`, as
    /// `take_in` does, and does not store.
    pub(super) async fn take_in_during_turn(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        rx: &mut Box<dyn EventReceiver>,
    ) -> bool {
        let hears = self.runtime.personality().hears_during_turn;
        let Some(under_way) = state.turn(thread).filter(|_| hears.from != HearsFrom::None) else {
            return false;
        };
        let work = under_way.work.clone();
        // In the order things reach it (issue 602): its own join of a thread stops the turn's
        // taking in, so that nothing of the thread is taken for the turn's before the agent
        // follows it; its own leave waits, after what came before it of the thread, which is
        // passed over as elsewhere - its leave of the turn's thread for the turn to end, which
        // uses its part there.
        let pick = |envelope: &Envelope, picked: Pick| match self.threads.own_change(envelope) {
            Some(OwnChange::Joined(..)) => Pick::Stop,
            Some(OwnChange::Left(_)) => Pick::PassOver,
            None if self.is_elsewhere(envelope, thread) => Pick::PassOver,
            None => picked,
        };
        let mut taken = false;
        // Where the last request in the turn's authority taken ahead was.
        let mut asked = None;
        loop {
            while let Some(event) = rx
                .try_recv_if(&|envelope: &Envelope| {
                    pick(envelope, hears.pick(&work, envelope, asked))
                })
                .await
            {
                taken = true;
                let span = envelope_span(&event.context, event.event.kind());
                async {
                    debug!("Received {} during a turn", event.describe());
                    // A request left over is answered by the turn under way.
                    self.take_in_said(state, event).await;
                }
                .instrument(span)
                .await;
            }
            let Some(request) = rx
                .try_recv_if(&|envelope: &Envelope| {
                    pick(envelope, hears.pick_request(&work, envelope))
                })
                .await
            else {
                break;
            };
            debug!("Received {} during a turn, ahead of what waited before it", request.describe());
            taken = true;
            asked = request.context.position;
        }
        state.heard = rx.heard();
        taken
    }

    /// Takes in `event` if it is something said, changed or noted - the same between turns
    /// (`take_in`), during one (`take_in_during_turn`), and for who left while a turn waits for a
    /// person (`AgentMachine::settle_waiting`, issues 482, 602): what others said is
    /// perceived as it comes (`perceive`), and so is a message modified or taken back since (issue
    /// 234); a reclassification is recorded as it is (issue 239), in the transcript where it holds
    /// the message on a branch, and so is who joined or left (issue 408); what a delegate gives it
    /// to read is what it was given (`AgentChannelState::given`, issue 557), a brief as one
    /// (`AgentChannelState::given_brief`, issue 619). A modification or
    /// revocation the transcript did not take is handed over (`Intake::hand_over`, issue 236),
    /// as the agent hears it. What it appends goes on the branch of the thread the envelope happens
    /// in (issue 602); its own join or leave of a thread changes the threads it follows
    /// (`Threads::follow`), each noted on the thread's branch first - its join on the branch it
    /// begins. Returns any other event, for the caller to handle.
    pub(super) async fn take_in_said(
        &self,
        state: &mut AgentChannelState,
        event: Envelope,
    ) -> Option<Envelope> {
        let own_change = self.threads.own_change(&event);
        if let Some(joined @ OwnChange::Joined(..)) = own_change {
            self.threads.follow(state, joined);
        }
        let thread = event.context.thread_id;
        let brief = event.is_brief();
        match event.event {
            ActorEvent::CompleteMessageGenerated(message) => {
                trace!("Heard {:?}", message.content);
                self.perceive(state, thread, vec![message]).await;
            }
            ActorEvent::MessageModified(modified) => {
                if let Some(change) = self.take_in_modified(state, modified).await {
                    (self.hand_over)(&*self.runtime, state, change).await;
                }
            }
            ActorEvent::MessageRevoked { message, at } => {
                if !state.record_change(TranscriptEntry::Revoked { message, at }) {
                    (self.hand_over)(
                        &*self.runtime,
                        state,
                        TranscriptEntry::Revoked { message, at },
                    )
                    .await;
                }
            }
            ActorEvent::MessageReclassified { message, classification } => {
                state.record_change(TranscriptEntry::Reclassified { message, classification });
            }
            // Given to read by a delegate (issue 557), as a skill loaded for it is given: its giver
            // is the message's sender, and the request to respond follows it. A brief is given as
            // one (issue 619), what came of a brief as any text.
            ActorEvent::GivenToRead { message, .. } if brief => state.given_brief(thread, message),
            ActorEvent::GivenToRead { message, .. } => {
                state.given(thread, message, None);
            }
            // Who joined or left (issue 408): noted on the agent's branch, asking nothing of it.
            ActorEvent::ParticipantJoined { .. } | ActorEvent::ParticipantLeft { .. } => {
                if let Some(entry) = event.entry() {
                    state.note_announced(thread, entry);
                }
                if let Some(left @ OwnChange::Left(_)) = own_change {
                    self.threads.follow(state, left);
                }
            }
            _ => return Some(event),
        }
        None
    }

    /// The next envelope `rx` holds already between turns, without waiting - what goes on with
    /// the batch a command ended (issue 269) -, the turns in the threads `waiting` waiting; `None`
    /// if nothing is to be taken now (`between_turns`).
    pub(super) async fn next_between_turns(
        &self,
        rx: &mut Box<dyn EventReceiver>,
        waiting: &BTreeSet<ThreadId>,
    ) -> Option<Envelope> {
        rx.try_recv_if(&|envelope: &Envelope| self.between_turns(envelope, waiting)).await
    }

    /// Whether `envelope` happens on another branch than the one of `thread`: of another thread
    /// (`Envelope::thread`), not of the whole channel, which reaches every branch.
    fn is_elsewhere(&self, envelope: &Envelope, thread: ThreadId) -> bool {
        envelope.thread().is_some() && envelope.context.thread_id != thread
    }
}

/// What `take_in` found in what it took in: what settles a turn set aside, taken alone (issue
/// 602), or a batch.
#[expect(
    clippy::large_enum_variant,
    reason = "handed to the machine boxed (`Input::TakenIn`), and most often a batch"
)]
pub(super) enum TakenIn {
    /// What settles a turn that waits for a person - a decision on an approval, answers to
    /// questions, another's leave -, which the machine records before anything else.
    Settled(Envelope),
    /// A batch: what it was asked, of one branch, and what ended it (`BatchTaken`).
    Batch(BatchTaken),
}

/// Nothing, if nothing was there to take.
impl Default for TakenIn {
    fn default() -> Self {
        TakenIn::Batch(BatchTaken::default())
    }
}

/// A batch taken in (`Intake::take_in`): what it was asked, of one branch, the command that ended
/// it, if one did, and the threads the agent was let go from meanwhile. Nothing, if nothing was
/// there to take (`Default`).
#[derive(Default)]
pub(super) struct BatchTaken {
    pub(super) asked: ToAnswer,
    pub(super) command: Option<Envelope>,
    /// The threads it left (issue 602), where it no longer answers what it was asked.
    pub(super) left: BTreeSet<ThreadId>,
}

/// What one turn is asked to answer (issues 234, 269): the last request to respond and the
/// requests to answer again in the order they came, all of one branch (`Intake::take_in`).
/// Nothing, if nothing was asked (`Default`).
#[derive(Default)]
pub(super) struct ToAnswer {
    pub(super) request: Option<Envelope>,
    pub(super) retries: Vec<Envelope>,
}

impl ToAnswer {
    /// Whether it asks nothing: no request to respond, and none to answer again.
    fn is_empty(&self) -> bool {
        self.request.is_none() && self.retries.is_empty()
    }

    /// The thread it was asked in, if anything was - the branch one turn answers it on.
    fn thread(&self) -> Option<ThreadId> {
        self.request.iter().chain(&self.retries).next().map(|asked| asked.context.thread_id)
    }

    /// Whether it was asked in a thread of `waiting`.
    fn waits(&self, waiting: &BTreeSet<ThreadId>) -> bool {
        self.thread().is_some_and(|thread| waiting.contains(&thread))
    }

    /// It followed by `next`, of its branch, both answered by one turn: the later request to
    /// respond, and the requests to answer again of both in order.
    fn then(self, next: ToAnswer) -> ToAnswer {
        let mut retries = self.retries;
        retries.extend(next.retries);
        ToAnswer { request: answered(self.request, next.request), retries }
    }
}

/// What the batches taken in asked that is yet to be answered (issues 269, 645): what came before
/// a person's request of an operation - a command, which their call carries out -, each of one
/// branch (`ToAnswer`), held in the order it came, for every agent's machine. What it hands out
/// keeps these rules:
/// - A command is handed out at once, as the batch it ended is taken in, so that it is carried out
///   where it came (issue 269); what is held is what was asked, never a command.
/// - The oldest held that may be answered now is answered first, and with it everything else held
///   of its branch: one turn answers a branch, for its last request (issue 567). What another
///   branch was asked stays held, in order, for a turn of its own.
/// - What was asked in the thread of a turn that waits for a person - a person's call - waits with
///   it (issue 645), and what comes meanwhile is answered past it.
/// - What was asked in a thread the agent left is no longer answered (issue 602) - also what was
///   asked there in the batch it left in after it joined again, which takes the leave for the
///   whole batch: rare, the join having to follow the leave as the agent reads it.
/// - Nothing else held is lost or handed out twice while the agent runs, and nothing empty is held.
///
/// What is held lives as long as the machine: a run that ends - stopped, or told to leave - while
/// a rest is held or waits ends without answering it, and where the agent stands in its history
/// is past it already.
#[derive(Default)]
pub(super) struct Batch(Vec<ToAnswer>);

/// What to handle of what is held and of a batch taken in (`Batch::take`).
pub(super) enum Taking {
    /// What the oldest branch that may be answered now was asked; nothing, if none may be.
    Whole(Box<ToAnswer>),
    /// The command that ended the batch just taken in, what it asked held.
    Command(Box<Envelope>),
}

impl Batch {
    /// Whether anything asked is held, to be answered before anything newer.
    pub(super) fn is_held(&self) -> bool {
        !self.0.is_empty()
    }

    /// Whether anything held may be answered now: not asked in a thread of `waiting`, the threads
    /// of the turns that wait (issue 645).
    pub(super) fn is_ready(&self, waiting: &BTreeSet<ThreadId>) -> bool {
        self.0.iter().any(|held| !held.waits(waiting))
    }

    /// What to handle now of what is held and of `taken` after it, by the rules of `Batch`: the
    /// command that ended `taken`, what it asked held; else what the oldest branch held that may
    /// be answered - not asked in a thread of `waiting` - was asked, the rest held in order; else
    /// nothing.
    pub(super) fn take(&mut self, taken: BatchTaken, waiting: &BTreeSet<ThreadId>) -> Taking {
        let BatchTaken { asked, command, left } = taken;
        if !asked.is_empty() {
            self.0.push(asked);
        }
        // Let go from a thread, it no longer answers what it was asked there (issue 602).
        self.0.retain(|held| !held.thread().is_some_and(|thread| left.contains(&thread)));
        if let Some(command) = command {
            return Taking::Command(Box::new(command));
        }
        let Some(at) = self.0.iter().position(|held| !held.waits(waiting)) else {
            return Taking::Whole(Box::default());
        };
        let oldest = self.0.remove(at);
        let thread = oldest.thread();
        // Nothing of its branch is held before it, which would not wait either: the rest of its
        // branch came after it.
        let (branch, held): (Vec<_>, Vec<_>) =
            mem::take(&mut self.0).into_iter().partition(|held| held.thread() == thread);
        self.0 = held;
        Taking::Whole(Box::new(branch.into_iter().fold(oldest, ToAnswer::then)))
    }
}

/// Which of two requests to respond, `earlier` and `later`, both taken in
/// for one turn, the turn answers: the later, in whose context it acts -
/// for the stronger reason of the two (issue 439), since a mention among
/// them is a reason to answer though the last request was only a choice.
fn answered(earlier: Option<Envelope>, later: Option<Envelope>) -> Option<Envelope> {
    let Some(mut later) = later else {
        return earlier;
    };
    let before = earlier.and_then(|earlier| earlier.event.request_reason());
    if let (Some(before), ActorEvent::ResponseRequested { reason }) = (before, &mut later.event) {
        *reason = (*reason).max(before);
    }
    Some(later)
}

/// What the tests read of what `take_in` found.
#[cfg(test)]
impl TakenIn {
    /// The batch taken in, which it is unless what it took settles a turn.
    fn batch(self) -> BatchTaken {
        match self {
            TakenIn::Batch(batch) => batch,
            TakenIn::Settled(settled) => panic!("a batch, not {}", settled.describe()),
        }
    }
}

/// What the tests make of an agent's intake past its own API.
#[cfg(test)]
impl Intake {
    /// The intake of an agent in a channel outside a session, perceiving through `processors`.
    fn detached(processors: Vec<ComponentImpl<dyn PerceiveInProcessor>>) -> Self {
        Self::new(detached_actor_runtime(AgentId::new()), processors)
    }

    /// This intake, of a personality that hears between the steps of a turn as `hears` says
    /// (issue 431), with a runtime of its own, following the threads it names.
    fn hearing(self, hears: HearsDuringTurn) -> Self {
        let personality = Personality {
            hears_during_turn: hears,
            ..Personality::clone(&self.runtime.personality())
        };
        let participant = detached_participant(self.runtime.agent().id);
        let runtime: Arc<dyn ActorRuntime> =
            Arc::new(AgentRuntime::in_test(participant).with_personality(personality));
        let threads = Threads::new(Arc::clone(&runtime), runtime.threads());
        Self { runtime, threads, ..self }
    }

    /// This intake, its agent taking part in `thread` as well as in its line (issue 602), with a
    /// runtime of its own - what `hearing` gave it before gone -, following the threads it names.
    pub(in crate::actor) fn taking_part_also_in(self, thread: ThreadId) -> Self {
        let participant = detached_participant(self.runtime.agent().id);
        let runtime = agent_runtime(participant.taking_part_also_in(thread));
        let threads = Threads::new(Arc::clone(&runtime), runtime.threads());
        Self { runtime, threads, ..self }
    }

    /// The runtime it reads the agent by.
    pub(in crate::actor) fn runtime(&self) -> Arc<dyn ActorRuntime> {
        Arc::clone(&self.runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::testing::Without;
    use crate::message::PerceiveInProcessor;
    use caelumora_api::component::ComponentImpl;
    use caelumora_api::runtime::ActorRuntime;
    use caelumora_api::transport::EventReceiver;
    use caelumora_domain::actor::{ActorId, EventContext, RequestReason, RetryTarget};
    use caelumora_domain::agent::{HearsDuringTurn, OthersWords};
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::component::ComponentFailPolicy;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::TurnId;
    use caelumora_domain::work::Work;
    use caelumora_kernel::transport::InMemoryEventReceiver;
    use chrono::Utc;
    use futures::future::BoxFuture;
    use std::future::ready;
    use std::sync::Arc;
    use tokio::sync::mpsc;

    fn said(text: &str) -> Message {
        Message { content: Some(text.to_string()), ..make_message(MessageId::new()) }
    }

    fn texts(messages: &[Message]) -> Vec<&str> {
        messages.iter().filter_map(|m| m.content.as_deref()).collect()
    }

    fn envelope(event: ActorEvent) -> Envelope {
        Envelope::new(EventContext::default(), event)
    }

    #[tokio::test]
    async fn what_others_said_with_text_is_given_once() {
        let alice = ActorId::User(UserId::new());
        let of_alice = |text: &str| Message {
            sender_id: alice,
            sender_name: "alice".to_string(),
            ..said(text)
        };
        let (first, second) = (of_alice("hello"), of_alice("how are you?"));
        let empty = Message { content: None, ..of_alice("") };
        let step = Message { internal: true, ..of_alice("thinking") };
        let ids = |messages: Vec<Message>| messages.into_iter().map(|m| m.id).collect::<Vec<_>>();
        let intake = Intake::detached(Vec::new());

        let mut state = AgentChannelState::default();
        intake.perceive(&mut state, ThreadId::default(), vec![first.clone()]).await;
        assert_eq!(
            ids(state.transcript.messages(ThreadId::default())),
            vec![first.id],
            "never sent anything: what others said"
        );
        state.transcript.start_anew(ThreadId::default());
        let heard = vec![empty.clone(), step.clone(), second.clone()];
        intake.perceive(&mut state, ThreadId::default(), heard).await;
        assert_eq!(
            ids(state.transcript.messages(ThreadId::default())),
            vec![second.id],
            "after what was sent, with text"
        );
        state.transcript.start_anew(ThreadId::default());
        assert!(state.transcript.messages(ThreadId::default()).is_empty(), "nothing new");
    }

    #[tokio::test]
    async fn everything_queued_is_heard_in_order_and_only_the_last_request_is_answered() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        let intake = Intake::detached(Vec::new());

        let heard = |text: &str| envelope(ActorEvent::CompleteMessageGenerated(said(text)));
        let mut last = envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned });
        last.context.initiator_id = ActorId::System;
        for event in [
            envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            heard("two"),
            envelope(ActorEvent::ResponseStarted { turn_id: TurnId::new() }),
            last,
            heard("three"),
        ] {
            tx.try_send(event).expect("room");
        }

        let request = intake
            .take_in(&mut state, heard("one"), &mut rx, &BTreeSet::new())
            .await
            .batch()
            .asked
            .request;
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["one", "two", "three"],
            "all of it, in order, also what came after the last request"
        );
        assert_eq!(
            request.map(|r| r.context.initiator_id),
            Some(ActorId::System),
            "the last request"
        );
        assert!(rx.try_recv().await.is_none(), "nothing left behind");

        let request = intake
            .take_in(&mut state, heard("four"), &mut rx, &BTreeSet::new())
            .await
            .batch()
            .asked
            .request;
        assert!(request.is_none(), "heard, but nobody asked");
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["one", "two", "three", "four"]
        );
    }

    /// Issue 439: of the requests a turn takes in, it answers the last - in
    /// whose context it acts - for the strongest reason among them, also
    /// across a command that ended a batch.
    #[tokio::test]
    async fn the_request_answered_keeps_the_strongest_reason() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        let intake = Intake::detached(Vec::new());
        let asked = |reason| envelope(ActorEvent::ResponseRequested { reason });
        let reason = |taken: &ToAnswer| match taken.request.as_ref().map(|r| &r.event) {
            Some(ActorEvent::ResponseRequested { reason }) => Some(*reason),
            _ => None,
        };

        let mut last = asked(RequestReason::Chosen);
        last.context.initiator_id = ActorId::System;
        tx.try_send(last).expect("room");
        let taken = intake
            .take_in(&mut state, asked(RequestReason::Mentioned), &mut rx, &BTreeSet::new())
            .await
            .batch();
        assert_eq!(
            taken.asked.request.as_ref().map(|r| r.context.initiator_id),
            Some(ActorId::System),
            "the last request"
        );
        assert_eq!(
            reason(&taken.asked),
            Some(RequestReason::Mentioned),
            "for the mention before it"
        );

        tx.try_send(asked(RequestReason::Mentioned)).expect("room");
        let taken = intake
            .take_in(&mut state, asked(RequestReason::Chosen), &mut rx, &BTreeSet::new())
            .await
            .batch();
        assert_eq!(
            reason(&taken.asked),
            Some(RequestReason::Mentioned),
            "a later mention is the stronger reason as well"
        );

        let only_chosen = intake
            .take_in(&mut state, asked(RequestReason::Chosen), &mut rx, &BTreeSet::new())
            .await
            .batch()
            .asked;
        assert_eq!(reason(&only_chosen), Some(RequestReason::Chosen), "chosen alone, chosen");
        let then = ToAnswer { request: Some(asked(RequestReason::Nudged)), retries: Vec::new() }
            .then(only_chosen);
        assert_eq!(reason(&then), Some(RequestReason::Nudged), "across a command, too");
    }

    /// Issue 602: what reaches the agent from a thread it does not follow - late, or by name, read
    /// again from the history as it was before the channel admitted a request only of one taking
    /// part - it does not take in: nothing of it on any branch, no request of it answered.
    #[tokio::test]
    async fn what_reaches_it_from_a_thread_it_does_not_follow_is_dropped() {
        let intake = Intake::detached(Vec::new());
        // The thread the detached runtime's agent takes part in.
        let (taking_part, elsewhere) = (ThreadId::default(), ThreadId::new());
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let aside = Message { sender_id: ActorId::User(UserId::new()), ..said("aside") };
        let from_elsewhere = in_thread(elsewhere, ActorEvent::CompleteMessageGenerated(aside));

        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let asked = |thread| {
            in_thread(thread, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned })
        };
        for event in [asked(taking_part), asked(elsewhere)] {
            tx.try_send(event).expect("room");
        }
        let mut state = AgentChannelState::default();
        let taken =
            intake.take_in(&mut state, from_elsewhere, &mut rx, &BTreeSet::new()).await.batch();
        assert!(state.transcript.messages(taking_part).is_empty(), "nothing of it on its branch");
        assert!(state.transcript.digest(elsewhere).is_none(), "nor on one of its own");
        assert!(state.thread(elsewhere).is_none(), "nor a part");
        let answered = taken.asked.request.map(|request| request.context.thread_id);
        assert_eq!(answered, Some(taking_part), "the request of its own thread alone");
        assert!(left_in(&mut rx).await.is_empty(), "nothing waits");
    }

    /// Issue 602: the agent follows a thread from its own join of it, as it takes the join in,
    /// and up to its own leave - what reached it of the thread before it left goes on that
    /// thread's branch, not on another, though taken in after the channel announced the leave -,
    /// and then holds nothing of the thread.
    #[tokio::test]
    async fn it_follows_a_thread_from_its_join_up_to_its_leave_in_the_order_they_reach_it() {
        let intake = Intake::detached(Vec::new());
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let heard = |text: &str| {
            let message = Message { sender_id: ActorId::User(UserId::new()), ..said(text) };
            in_thread(there, ActorEvent::CompleteMessageGenerated(message))
        };
        let name = "helper".to_string();
        let its_join = ActorEvent::ParticipantJoined {
            participant: intake.runtime.actor_id(),
            name: name.clone(),
            into_channel: false,
        };
        let until = Position::START;
        let its_leave = ActorEvent::ParticipantLeft {
            participant: intake.runtime.actor_id(),
            name,
            until,
            out_of_channel: false,
        };
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        tx.try_send(heard("in there")).expect("room");

        let mut state = AgentChannelState::default();
        intake.take_in(&mut state, in_thread(there, its_join), &mut rx, &BTreeSet::new()).await;
        assert_eq!(texts(&state.transcript.messages(there)), ["in there"], "on its branch there");
        assert!(state.transcript.messages(joined).is_empty(), "nothing on the other");

        tx.try_send(in_thread(there, its_leave)).expect("room");
        intake.take_in(&mut state, heard("before it left"), &mut rx, &BTreeSet::new()).await;
        assert!(state.transcript.messages(joined).is_empty(), "nothing of the thread it left");
        assert!(!state.threads_held().contains(&there), "and nothing held there any more");
        intake.take_in(&mut state, heard("later"), &mut rx, &BTreeSet::new()).await;
        assert!(
            state.transcript.messages(there).is_empty(),
            "no longer followed: taken in nowhere"
        );
        assert!(state.transcript.messages(joined).is_empty(), "not on another branch either");
    }

    /// Issue 602: a request to respond on another branch than the one to be answered ends the
    /// batch and waits, unheard, with what follows it, for a turn of its own: the oldest request is
    /// answered first, and nothing of the other branch has to be stored meanwhile.
    #[tokio::test]
    async fn a_request_of_another_branch_ends_the_batch_and_waits() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let intake = Intake::detached(Vec::new()).taking_part_also_in(there);
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let asked = |thread| {
            in_thread(thread, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned })
        };
        let heard = |thread, text: &str| {
            let message = Message { sender_id: ActorId::User(UserId::new()), ..said(text) };
            in_thread(thread, ActorEvent::CompleteMessageGenerated(message))
        };
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        for event in [heard(joined, "here"), asked(there), heard(joined, "after")] {
            tx.try_send(event).expect("room");
        }

        let mut state = AgentChannelState::default();
        let taken =
            intake.take_in(&mut state, asked(joined), &mut rx, &BTreeSet::new()).await.batch();
        let answered = taken.asked.request.map(|request| request.context.thread_id);
        assert_eq!(answered, Some(joined), "the oldest request");
        assert_eq!(texts(&state.transcript.messages(joined)), ["here"], "up to the other's");
        assert!(state.transcript.digest(there).is_none(), "nothing heard on the other branch");
        let waiting: Vec<_> = left_in(&mut rx).await.into_iter().map(|(kind, _)| kind).collect();
        assert_eq!(
            waiting,
            ["ResponseRequested", "CompleteMessageGenerated"],
            "the other's request waits, with what follows it"
        );
    }

    /// Issue 645 (the review of 681a96fb): a request to answer again on another branch than the
    /// batch's ends the batch too, and waits - every batch is of one branch, which one turn
    /// answers: a retry of another thread is not accepted for a turn that answers this one, nor a
    /// request of another thread left to a turn that answers a retry.
    #[tokio::test]
    async fn a_retry_of_another_branch_ends_the_batch_and_waits() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let intake = Intake::detached(Vec::new()).taking_part_also_in(there);
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let asked = |thread| {
            in_thread(thread, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned })
        };
        let retried = |thread| {
            let target = RetryTarget::Message(MessageId::new());
            let author = ActorId::User(UserId::new());
            in_thread(thread, ActorEvent::RetryRequested { target, author })
        };
        for (first, then, waits) in [
            (asked(joined), retried(there), "RetryRequested"),
            (retried(joined), asked(there), "ResponseRequested"),
        ] {
            let (tx, rx) = mpsc::channel(8);
            let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
            tx.try_send(then).expect("room");
            let mut state = AgentChannelState::default();
            let taken = intake.take_in(&mut state, first, &mut rx, &BTreeSet::new()).await.batch();
            let threads: Vec<_> = taken
                .asked
                .request
                .iter()
                .chain(&taken.asked.retries)
                .map(|e| e.context.thread_id)
                .collect();
            assert_eq!(threads, [joined], "{waits}: what was asked on the first branch alone");
            let left: Vec<_> = left_in(&mut rx).await.into_iter().map(|(kind, _)| kind).collect();
            assert_eq!(left, [waits], "the other branch's waits");
        }
    }

    /// What happens on another branch than the turn's is passed over, during the turn and as it
    /// ends (issue 602), for a turn there: a turn begun on the branch of another thread takes in
    /// none of what happens in the agent's own, and drops no request of it, which a turn there
    /// takes and drops.
    #[tokio::test]
    async fn a_turn_takes_in_nothing_of_another_branch() {
        let alice = ActorId::User(UserId::new());
        let hers = EventContext { initiator_id: alice, ..EventContext::default() };
        let aside = Message { sender_id: alice, ..said("aside") };
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::Mentioned };
        for (thread, takes) in [(ThreadId::default(), true), (ThreadId::new(), false)] {
            let (tx, rx) = mpsc::channel(8);
            let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
            for event in [ActorEvent::CompleteMessageGenerated(aside.clone()), asked.clone()] {
                tx.try_send(Envelope::new(hers.clone(), event)).expect("room");
            }
            let intake = Intake::detached(Vec::new())
                .hearing(HearsDuringTurn { from: HearsFrom::Users, ..Default::default() });
            let mut state = AgentChannelState::default();
            let work =
                Work::new(hers.clone(), None, Classification::CHANNEL_DEFAULT, Default::default());
            state.begin_turn(thread, work);
            assert_eq!(
                intake.take_in_during_turn(&mut state, thread, &mut rx).await,
                takes,
                "{takes}"
            );
            assert_eq!(left_in(&mut rx).await.len(), if takes { 0 } else { 2 }, "{takes}");

            let (tx, rx) = mpsc::channel(8);
            let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
            tx.try_send(Envelope::new(hers.clone(), asked.clone())).expect("room");
            intake.drop_answered(&mut state, thread, alice, &mut rx).await;
            assert_eq!(left_in(&mut rx).await.len(), if takes { 0 } else { 1 }, "{takes}");
        }
    }

    /// Issue 602: the agent's own leave of a thread keeps its place among what reaches it - during
    /// a turn in another thread it waits after what came before it of the thread, which then goes
    /// on that thread's branch, not the turn's -, and taken in with a request of the thread, it
    /// drops the request (`Batch::take`): let go from the thread, the agent no longer answers
    /// there.
    #[tokio::test]
    async fn its_leave_of_a_thread_keeps_its_place_and_drops_what_it_was_asked_there() {
        let alice = ActorId::User(UserId::new());
        let intake = Intake::detached(Vec::new())
            .hearing(HearsDuringTurn { from: HearsFrom::Users, ..Default::default() });
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let in_there = |event| {
            let context =
                EventContext { thread_id: there, initiator_id: alice, ..Default::default() };
            Envelope::new(context, event)
        };
        let name = "helper".to_string();
        let its_join = || ActorEvent::ParticipantJoined {
            participant: intake.runtime.actor_id(),
            name: name.clone(),
            into_channel: false,
        };
        let until = Position::START;
        let its_leave = || ActorEvent::ParticipantLeft {
            participant: intake.runtime.actor_id(),
            name: name.clone(),
            until,
            out_of_channel: false,
        };
        let aside = Message { sender_id: alice, ..said("before it left") };
        let mut state = AgentChannelState::default();
        intake.take_in_said(&mut state, in_there(its_join())).await;
        under_way_for(&mut state, alice);
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        tx.try_send(in_there(ActorEvent::CompleteMessageGenerated(aside))).expect("room");
        tx.try_send(in_there(its_leave())).expect("room");

        assert!(
            !intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
            "nothing for the turn"
        );
        let first = rx.try_recv().await.expect("what waited");
        intake.take_in(&mut state, first, &mut rx, &BTreeSet::new()).await;
        assert!(texts(&state.transcript.messages(joined)).is_empty(), "not on the turn's branch");
        assert!(!state.threads_held().contains(&there), "the thread left after it");

        intake.take_in_said(&mut state, in_there(its_join())).await;
        tx.try_send(in_there(its_leave())).expect("room");
        let asked = in_there(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned });
        let taken = intake.take_in(&mut state, asked, &mut rx, &BTreeSet::new()).await.batch();
        assert!(taken.left.contains(&there), "the thread it left comes with the batch");
        // Held there before it left, from a batch a command ended.
        let mut batch = Batch::default();
        let commanded = ActorEvent::CommandRequested {
            command: "note".to_string(),
            args: String::new(),
            agent: ActorId::None,
        };
        let held = BatchTaken {
            asked: ToAnswer {
                request: Some(in_there(ActorEvent::ResponseRequested {
                    reason: RequestReason::Mentioned,
                })),
                retries: Vec::new(),
            },
            command: Some(in_there(commanded)),
            left: BTreeSet::new(),
        };
        assert!(matches!(batch.take(held, &BTreeSet::new()), Taking::Command(_)), "carried out");
        let handed = batch.take(taken, &BTreeSet::new());
        assert!(
            matches!(handed, Taking::Whole(asked) if asked.is_empty()),
            "let go from the thread, it answers nothing there"
        );
        assert!(!batch.is_held(), "nor what it held of it");
    }

    /// A turn begun for `initiator` in a channel classified as the default, in `state`, in
    /// `ThreadId::default()`, as an agent's actor begins one.
    fn under_way_for(state: &mut AgentChannelState, initiator: ActorId) {
        let context = EventContext { initiator_id: initiator, ..EventContext::default() };
        let work = Work::new(context, None, Classification::CHANNEL_DEFAULT, Default::default());
        state.begin_turn(ThreadId::default(), work);
    }

    /// A request to respond that is the very next event as a turn ends, in its authority, is
    /// answered by that turn and dropped (issue 567); one behind something unheard, or in
    /// another's authority, stays for a turn of its own.
    #[tokio::test]
    async fn a_request_right_after_a_turn_in_its_authority_is_answered_by_it() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let in_authority = |initiator, event| {
            Envelope::new(
                EventContext { initiator_id: initiator, ..EventContext::default() },
                event,
            )
        };
        let asked = |initiator| {
            in_authority(initiator, ActorEvent::ResponseRequested { reason: RequestReason::Nudged })
        };
        let left_after = |events: Vec<Envelope>| async move {
            let (tx, rx) = mpsc::channel(8);
            let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
            for event in events {
                tx.try_send(event).expect("room");
            }
            let intake = Intake::detached(Vec::new());
            let state = &mut AgentChannelState::default();
            intake.drop_answered(state, ThreadId::default(), alice, &mut rx).await;
            let mut left = Vec::new();
            while let Some(event) = rx.try_recv().await {
                left.push(event.event.kind());
            }
            left
        };

        assert!(left_after(vec![asked(alice)]).await.is_empty(), "answered by the turn");
        assert_eq!(
            left_after(vec![asked(alice), asked(alice)]).await,
            ["ResponseRequested"],
            "the very next one alone"
        );
        assert_eq!(left_after(vec![asked(bob)]).await, ["ResponseRequested"], "another's");
        let said_since = in_authority(alice, ActorEvent::CompleteMessageGenerated(said("more")));
        assert_eq!(
            left_after(vec![said_since, asked(alice)]).await,
            ["CompleteMessageGenerated", "ResponseRequested"],
            "behind something unheard: the conversation stands otherwise"
        );
    }

    #[tokio::test]
    async fn during_a_turn_what_may_be_heard_is_taken_up_to_the_first_event_that_has_to_wait() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let alice = ActorId::User(UserId::new());
        let mut state = AgentChannelState::default();
        let intake = Intake::detached(Vec::new())
            .hearing(HearsDuringTurn { from: HearsFrom::Users, ..Default::default() });
        under_way_for(&mut state, alice);
        let in_her_authority = |event: ActorEvent| {
            Envelope::new(EventContext { initiator_id: alice, ..EventContext::default() }, event)
        };
        let of_alice = |text: &str| {
            in_her_authority(ActorEvent::CompleteMessageGenerated(Message {
                sender_id: alice,
                ..said(text)
            }))
        };
        let command = in_her_authority(ActorEvent::CommandRequested {
            command: "mark".to_string(),
            args: String::new(),
            agent: ActorId::None,
        });
        for event in [
            of_alice("one"),
            in_her_authority(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            of_alice("two"),
            command,
            of_alice("three"),
        ] {
            tx.try_send(event).expect("room");
        }

        assert!(
            intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
            "it took something in"
        );
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["one", "two"],
            "what was said before the command"
        );
        let turn = state.turn(ThreadId::default()).expect("still under way");
        assert_eq!(
            turn.work.context.transcript,
            state.transcript.digest(ThreadId::default()),
            "the turn's next call is given it"
        );
        let mut left = Vec::new();
        while let Some(event) = rx.try_recv().await {
            left.push(event.event.kind());
        }
        assert_eq!(
            left,
            ["CommandRequested", "CompleteMessageGenerated"],
            "the command and what follows it wait, in order; the request was the turn's"
        );
    }

    /// What bob and alice say during alice's turn, each at its position:
    /// bob's words and request, alice's words and request, bob's words
    /// and request again.
    fn bob_then_alice_then_bob(alice: ActorId, bob: ActorId) -> Vec<Envelope> {
        let at = |seq: u64, initiator: ActorId, event: ActorEvent| {
            Envelope::new(
                EventContext {
                    initiator_id: initiator,
                    position: Some(Position::new(seq)),
                    ..EventContext::default()
                },
                event,
            )
        };
        let of = |seq, sender: ActorId, text: &str| {
            at(
                seq,
                sender,
                ActorEvent::CompleteMessageGenerated(Message { sender_id: sender, ..said(text) }),
            )
        };
        vec![
            of(0, bob, "his first"),
            at(1, bob, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            of(2, alice, "hers"),
            at(3, alice, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            of(4, bob, "his second"),
            at(5, bob, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
        ]
    }

    /// What `rx` holds still, as the kinds of its events and their
    /// positions.
    async fn left_in(rx: &mut Box<dyn EventReceiver>) -> Vec<(&'static str, u64)> {
        let mut left = Vec::new();
        while let Some(event) = rx.try_recv().await {
            left.push((
                event.event.kind(),
                event.context.position.map_or(u64::MAX, |seq| seq.get()),
            ));
        }
        left
    }

    /// Issue 435: with `others: when_asked`, alice asking after bob spoke
    /// lets her turn hear him up to her request; his requests wait, and
    /// what he says after it waits too.
    #[tokio::test]
    async fn during_a_turn_its_initiator_asking_again_lets_it_hear_what_another_said_before() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let mut state = AgentChannelState::default();
        for event in bob_then_alice_then_bob(alice, bob) {
            tx.try_send(event).expect("room");
        }
        let intake = Intake::detached(Vec::new())
            .hearing(HearsDuringTurn { from: HearsFrom::Users, others: OthersWords::WhenAsked });
        under_way_for(&mut state, alice);

        assert!(
            intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
            "it took something in"
        );
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["his first", "hers"],
            "what was said before her request, in order"
        );
        assert!(
            state.heard.has(Position::new(3)) && !state.heard.has(Position::new(1)),
            "where it stands: his request not taken"
        );
        assert_eq!(
            left_in(&mut rx).await,
            [("ResponseRequested", 1), ("CompleteMessageGenerated", 4), ("ResponseRequested", 5)],
            "his requests and what he said after hers wait, in order"
        );
    }

    /// Issue 435: with `others: wait`, or when only bob asks, nothing he
    /// said is heard.
    #[tokio::test]
    async fn during_a_turn_anothers_request_or_waiting_lets_it_hear_nothing_of_him() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        for (others, said) in [
            (OthersWords::Wait, bob_then_alice_then_bob(alice, bob)),
            (
                OthersWords::WhenAsked,
                bob_then_alice_then_bob(alice, bob)
                    .into_iter()
                    .filter(|e| e.context.initiator_id == bob)
                    .collect(),
            ),
        ] {
            let (tx, rx) = mpsc::channel(8);
            let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
            let mut state = AgentChannelState::default();
            let count = said.len();
            for event in said {
                tx.try_send(event).expect("room");
            }
            let intake = Intake::detached(Vec::new())
                .hearing(HearsDuringTurn { from: HearsFrom::Users, others });
            under_way_for(&mut state, alice);
            assert!(
                !intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
                "{others:?}: nothing taken in"
            );
            assert_eq!(left_in(&mut rx).await.len(), count, "{others:?}: all of it waits");
        }
    }

    /// Issue 435: a command between bob's words and alice's request stays
    /// a barrier: her request lifts nothing past it.
    #[tokio::test]
    async fn during_a_turn_a_command_before_its_initiators_request_lifts_nothing() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let mut state = AgentChannelState::default();
        let mut said = bob_then_alice_then_bob(alice, bob);
        let command = ActorEvent::CommandRequested {
            command: "mark".to_string(),
            args: String::new(),
            agent: ActorId::None,
        };
        said.insert(
            2,
            Envelope::new(EventContext { initiator_id: alice, ..EventContext::default() }, command),
        );
        for event in said {
            tx.try_send(event).expect("room");
        }
        let intake = Intake::detached(Vec::new())
            .hearing(HearsDuringTurn { from: HearsFrom::Users, others: OthersWords::WhenAsked });
        under_way_for(&mut state, alice);
        assert!(
            !intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
            "nothing taken in"
        );
        assert_eq!(left_in(&mut rx).await.len(), 7, "all of it waits");
    }

    #[tokio::test]
    async fn between_turns_nothing_is_taken_in_as_during_one() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        tx.try_send(envelope(ActorEvent::CompleteMessageGenerated(said("one")))).expect("room");
        let intake = Intake::detached(Vec::new())
            .hearing(HearsDuringTurn { from: HearsFrom::All, ..Default::default() });
        assert!(
            !intake.take_in_during_turn(&mut state, ThreadId::default(), &mut rx).await,
            "no turn, nothing taken"
        );
        assert!(rx.try_recv().await.is_some(), "it waits for take_in");
    }

    #[tokio::test]
    async fn a_command_ends_the_batch_and_what_follows_it_stays_queued() {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        let intake = Intake::detached(Vec::new());
        let heard = |text: &str| envelope(ActorEvent::CompleteMessageGenerated(said(text)));
        let command = envelope(ActorEvent::CommandRequested {
            command: "mark".to_string(),
            args: String::new(),
            agent: ActorId::None,
        });
        for event in [
            envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            heard("two"),
            command,
            heard("three"),
            envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
        ] {
            tx.try_send(event).expect("room");
        }

        let first =
            intake.take_in(&mut state, heard("one"), &mut rx, &BTreeSet::new()).await.batch();
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["one", "two"],
            "what was said before the command"
        );
        assert!(
            matches!(
                first.command.as_ref().map(|c| &c.event),
                Some(ActorEvent::CommandRequested { .. })
            ),
            "the command that ended the batch"
        );
        assert!(first.asked.request.is_some(), "the request before it is kept");

        // The actor carries it out here, then takes in the rest.
        let next = rx.try_recv().await.expect("what follows the command stays queued");
        let rest = intake.take_in(&mut state, next, &mut rx, &BTreeSet::new()).await.batch();
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["one", "two", "three"],
            "in the order it was said"
        );
        assert!(rest.command.is_none(), "no command left");
        let all = first.asked.then(rest.asked);
        assert!(all.request.is_some(), "the later request");
    }

    // Writes down what it is handed, where it is handed it.
    fn noted<'a>(
        _: &'a dyn ActorRuntime,
        state: &'a mut AgentChannelState,
        change: TranscriptEntry,
    ) -> BoxFuture<'a, ()> {
        let text = match change {
            TranscriptEntry::Modified { message } => {
                format!("modified: {}", message.content.unwrap_or_default())
            }
            TranscriptEntry::Revoked { .. } => "taken back".to_string(),
            _ => "something else".to_string(),
        };
        state.transcript.push(ThreadId::default(), said(&text));
        Box::pin(ready(()))
    }

    #[tokio::test]
    async fn a_change_is_recorded_where_the_transcript_holds_the_message_and_handed_over_where_it_does_not(
    ) {
        let (tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        let given = said("given");
        let kept = said("kept");
        state.perceive(ThreadId::default(), vec![given.clone()]);
        state.transcript.start_anew(ThreadId::default());
        state.perceive(ThreadId::default(), vec![kept.clone()]);
        let modified = |message: &Message, text: &str| {
            envelope(ActorEvent::MessageModified(Message {
                content: Some(text.to_string()),
                ..message.clone()
            }))
        };
        let heard = |text: &str| envelope(ActorEvent::CompleteMessageGenerated(said(text)));
        let noting = Intake::detached(Vec::new()).handing_over(noted);
        tx.try_send(modified(&given, "given, corrected")).expect("room");
        tx.try_send(heard("and then")).expect("room");
        tx.try_send(envelope(ActorEvent::MessageRevoked { message: given.id, at: Utc::now() }))
            .expect("room");
        tx.try_send(envelope(ActorEvent::MessageRevoked {
            message: MessageId::new(),
            at: Utc::now(),
        }))
        .expect("room");
        noting
            .take_in(&mut state, modified(&kept, "kept, corrected"), &mut rx, &BTreeSet::new())
            .await;

        assert_eq!(texts(&state.transcript.messages(ThreadId::default())), ["kept, corrected", "modified: given, corrected", "and then", "taken back", "taken back"],
            "on a branch the transcript takes it; off it, it is handed over where it came - also what the agent never held: whether that is anything to tell is the actor's to see");

        // A modification of which nothing passes the processors takes the
        // message back in the transcript; the channel's history keeps what
        // was said (issue 417).
        let stages: Vec<ComponentImpl<dyn PerceiveInProcessor>> = vec![ComponentImpl {
            id: "no-spam".to_string(),
            fail_policy: ComponentFailPolicy::FailClosed,
            facet: Arc::new(Without(Some("spam"))),
        }];
        Intake::detached(stages)
            .handing_over(noted)
            .take_in(&mut state, modified(&kept, "kept, spam"), &mut rx, &BTreeSet::new())
            .await;
        assert_eq!(
            texts(&state.transcript.messages(ThreadId::default())),
            ["modified: given, corrected", "and then", "taken back", "taken back"],
            "no longer given, and nothing handed over"
        );
    }

    /// A reclassification is recorded where the transcript holds the message, and handed over
    /// nowhere: a remote agent knows no labels.
    #[tokio::test]
    async fn a_reclassification_is_recorded_where_the_transcript_holds_the_message_and_handed_over_nowhere(
    ) {
        let (_tx, rx) = mpsc::channel(8);
        let mut rx: Box<dyn EventReceiver> = Box::new(InMemoryEventReceiver::new(rx));
        let mut state = AgentChannelState::default();
        let noting = Intake::detached(Vec::new()).handing_over(noted);
        let earlier = said("earlier");
        state.perceive(ThreadId::default(), vec![earlier.clone()]);
        state.transcript.start_anew(ThreadId::default());
        let public = Classification::PUBLIC;
        let before = state.transcript.end();
        noting
            .take_in(
                &mut state,
                envelope(ActorEvent::MessageReclassified {
                    message: earlier.id,
                    classification: public.clone(),
                }),
                &mut rx,
                &BTreeSet::new(),
            )
            .await;
        assert_eq!(
            state.transcript.end(),
            before,
            "off the transcript's path: nothing recorded, nothing handed over"
        );
        let mut on_path = AgentChannelState::default();
        on_path.perceive(ThreadId::default(), vec![earlier.clone()]);
        noting
            .take_in(
                &mut on_path,
                envelope(ActorEvent::MessageReclassified {
                    message: earlier.id,
                    classification: public.clone(),
                }),
                &mut rx,
                &BTreeSet::new(),
            )
            .await;
        assert_eq!(
            on_path
                .transcript
                .messages(ThreadId::default())
                .first()
                .map(|m| m.classification.clone()),
            Some(public),
            "on it, recorded"
        );
    }

    /// Batches taken in, written as the traces of what an agent's machine is handed of them
    /// (`Batch::take`): each request to respond, request to answer again and command is named for
    /// its thread and its place - `a1` the first of thread `a` -, so that a trace shows which one a
    /// turn answers.
    struct Trace {
        batch: Batch,
        threads: Vec<(char, ThreadId)>,
    }

    impl Trace {
        fn new() -> Self {
            Self { batch: Batch::default(), threads: Vec::new() }
        }

        fn thread(&mut self, name: char) -> ThreadId {
            if let Some((_, thread)) = self.threads.iter().find(|(n, _)| *n == name) {
                return *thread;
            }
            let thread = ThreadId::new();
            self.threads.push((name, thread));
            thread
        }

        /// The event `event` named `name`, in the thread its first letter names.
        fn event(&mut self, name: &str, event: ActorEvent) -> Envelope {
            let thread = self.thread(name.chars().next().expect("a thread"));
            let context = EventContext {
                thread_id: thread,
                sender_name: name.to_string(),
                ..EventContext::default()
            };
            Envelope::new(context, event)
        }

        /// A batch of the request to respond `request`, if any, and the requests to answer again
        /// `retries`, ended by the command `command`, if any.
        fn taken(
            &mut self,
            request: Option<&str>,
            retries: &[&str],
            command: Option<&str>,
        ) -> BatchTaken {
            let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
            let retried = || ActorEvent::RetryRequested {
                target: RetryTarget::Message(MessageId::new()),
                author: ActorId::None,
            };
            let commanded = || ActorEvent::CommandRequested {
                command: "note".to_string(),
                args: String::new(),
                agent: ActorId::None,
            };
            let mut taken = BatchTaken {
                asked: ToAnswer {
                    request: request.map(|name| self.event(name, asked)),
                    retries: Vec::new(),
                },
                command: command.map(|name| self.event(name, commanded())),
                ..BatchTaken::default()
            };
            for name in retries {
                let retry = self.event(name, retried());
                taken.asked.retries.push(retry);
            }
            taken
        }

        /// What the machine is handed as it takes in a batch in which it left the thread `name`.
        fn leaves(&mut self, name: char, waiting: &str) -> String {
            let left = BTreeSet::from([self.thread(name)]);
            let taken = BatchTaken { left, ..BatchTaken::default() };
            self.take(taken, waiting)
        }

        /// The threads named in `names`, as `waiting` holds them.
        fn waiting(&mut self, names: &str) -> BTreeSet<ThreadId> {
            names.chars().map(|name| self.thread(name)).collect()
        }

        /// Whether a rest is held that may be taken in, the turns in the threads `waiting` waiting.
        fn is_ready(&mut self, waiting: &str) -> bool {
            let waiting = self.waiting(waiting);
            self.batch.is_ready(&waiting)
        }

        /// What the machine is handed of `taken`, the turns in the threads `waiting` waiting.
        fn take(&mut self, taken: BatchTaken, waiting: &str) -> String {
            let waiting = self.waiting(waiting);
            let name = |envelope: &Envelope| envelope.context.sender_name.clone();
            match self.batch.take(taken, &waiting) {
                Taking::Command(command) => format!("carries out {}", name(&command)),
                Taking::Whole(whole) => {
                    let retried =
                        whole.retries.iter().map(|retry| format!("retry {}", name(retry)));
                    let asked: Vec<_> = whole.request.iter().map(name).chain(retried).collect();
                    match asked.is_empty() {
                        true => "answers nothing".to_string(),
                        false => format!("answers {}", asked.join(" + ")),
                    }
                }
            }
        }

        /// What the machine is handed as it takes in a batch of `request` ended by `command`.
        fn takes(&mut self, request: Option<&str>, command: Option<&str>, waiting: &str) -> String {
            self.takes_retrying(request, &[], command, waiting)
        }

        /// The same of a batch that also asks to answer again `retries`.
        fn takes_retrying(
            &mut self,
            request: Option<&str>,
            retries: &[&str],
            command: Option<&str>,
            waiting: &str,
        ) -> String {
            let taken = self.taken(request, retries, command);
            self.take(taken, waiting)
        }

        /// What the machine is handed as it takes in with nothing queued: the next of what it
        /// holds, as it does between turns while a rest may be taken in.
        fn next(&mut self, waiting: &str) -> String {
            self.take(BatchTaken::default(), waiting)
        }
    }

    /// Issue 269: a command is carried out where it came; the request before it is answered with
    /// what follows it, once it is carried out.
    #[test]
    fn what_came_before_a_command_is_held_until_what_follows_it() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert!(trace.is_ready(""), "the rest held");
        assert_eq!(trace.takes(Some("a3"), None, ""), "answers a3", "one turn, the last request");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the reviews of 5a and 681a96fb): a rest that waits with a person's call in its
    /// thread stays held - its request and its retries -, while a batch in another thread ended by
    /// a command is carried out at once and its rest answered first; the rest that waited is
    /// answered once the call ended.
    #[test]
    fn a_rest_that_waits_keeps_what_comes_meanwhile() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(Some("w1"), &["w2"], Some("w3"), ""), "carries out w3");
        assert!(!trace.is_ready("w"), "it waits with the call");
        assert_eq!(trace.takes(Some("x1"), Some("x2"), "w"), "carries out x2", "at once");
        assert!(trace.is_ready("w"), "the rest of x may be taken in");
        assert_eq!(trace.next("w"), "answers x1");
        assert!(!trace.is_ready("w"), "what waits still held");
        assert_eq!(trace.next(""), "answers w1 + retry w2", "once the call ended, retry and all");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of 2a02da21): a rest is not folded into a request of another thread -
    /// one turn answers one of them, and the other would be lost -, but answered first.
    #[test]
    fn a_rest_is_not_folded_into_a_request_of_another_thread() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), None, ""), "answers a1", "the older rest");
        assert_eq!(trace.next(""), "answers b1", "then the batch held behind it");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of da2e628f): rests of several threads, each held by a command that
    /// followed its request, are answered in the order their requests came, every command carried
    /// out where it came.
    #[test]
    fn rests_of_several_threads_are_answered_oldest_first() {
        let mut trace = Trace::new();
        let handed = [
            trace.takes(Some("a1"), Some("a2"), ""),
            trace.takes(Some("b1"), Some("b2"), ""),
            trace.takes(Some("c1"), Some("c2"), ""),
            trace.next(""),
            trace.next(""),
            trace.next(""),
        ];
        let expected = [
            "carries out a2",
            "carries out b2",
            "carries out c2",
            "answers a1",
            "answers b1",
            "answers c1",
        ];
        assert_eq!(handed, expected);
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of b8d2ed9b): a command taken in while an older rest is held is
    /// carried out at once, where it came - not after the older rest's turn, on a conversation
    /// that holds what followed it.
    #[test]
    fn a_command_behind_an_older_rest_is_carried_out_at_once() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.next(""), "answers a1");
        assert_eq!(trace.next(""), "answers b1");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of b8d2ed9b), issue 567: a branch is answered once, for its last
    /// request, also where a batch of another thread is held between its requests.
    #[test]
    fn a_branch_is_answered_once_past_another_held() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.takes(Some("c1"), None, ""), "answers a1");
        assert_eq!(trace.takes(Some("b3"), None, ""), "answers b3", "b once, its last request");
        assert_eq!(trace.next(""), "answers c1");
        assert!(!trace.batch.is_held());
    }

    /// The same where the rest of a branch waited with a person's call there: what was asked
    /// there meanwhile is answered with it, in one turn.
    #[test]
    fn a_branch_that_waited_is_answered_once() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), "w"), "carries out b2");
        assert_eq!(trace.takes(Some("w3"), None, ""), "answers w3", "w once, its last request");
        assert_eq!(trace.next(""), "answers b1");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of b8d2ed9b): an empty batch is never held - with nothing held, nor
    /// with a rest that waits.
    #[test]
    fn an_empty_batch_is_not_held() {
        let mut trace = Trace::new();
        assert_eq!(trace.next(""), "answers nothing");
        assert!(!trace.batch.is_held());
        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.next("w"), "answers nothing");
        assert_eq!(trace.next(""), "answers w1");
        assert!(!trace.batch.is_held(), "nothing left");
    }

    /// Issue 645 (the review of 681a96fb, its first trace): a rest that only asks to answer again
    /// is of the branch it was asked in - not folded into another's turn, past what its own
    /// branch was asked before it, but answered with that, in one turn.
    #[test]
    fn a_retry_is_answered_with_its_branch() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.takes_retrying(None, &["b3"], Some("b4"), ""), "carries out b4");
        assert_eq!(trace.next(""), "answers a1");
        assert_eq!(trace.next(""), "answers b1 + retry b3");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of 681a96fb): a rest of retries alone is held, and where it was asked
    /// in the thread of a person's call that waits, it waits with the call.
    #[test]
    fn a_rest_of_retries_alone_is_held_and_waits_with_its_branch() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(None, &["w1"], Some("w2"), ""), "carries out w2");
        assert!(trace.batch.is_held(), "the retry held");
        assert_eq!(trace.takes(Some("b3"), None, "w"), "answers b3", "past what waits");
        assert_eq!(trace.next(""), "answers retry w1", "once the call ended");
        assert!(!trace.batch.is_held());
    }

    /// Issue 645 (the review of 681a96fb): the requests to answer again of a branch, held apart by
    /// commands, are answered with its last request, in the order they came.
    #[test]
    fn the_retries_of_a_branch_are_answered_in_order() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(None, &["a1"], Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes_retrying(None, &["a3"], Some("a4"), ""), "carries out a4");
        assert_eq!(
            trace.takes_retrying(Some("a5"), &["a6"], None, ""),
            "answers a5 + retry a1 + retry a3 + retry a6"
        );
        assert!(!trace.batch.is_held());
    }

    /// The review of ee84f42a: what was asked in a thread the agent left is dropped also where the
    /// batch it left in ends at a command, and where a turn in the thread waits for a person.
    #[test]
    fn a_leave_drops_what_was_asked_there_also_with_a_command_and_while_it_waits() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("t1"), Some("t2"), ""), "carries out t2");
        let mut taken = trace.taken(Some("a1"), &[], Some("a2"));
        let left = trace.thread('t');
        taken.left.insert(left);
        assert_eq!(trace.take(taken, ""), "carries out a2");
        assert_eq!(trace.next(""), "answers a1", "nothing of t");
        assert!(!trace.batch.is_held());

        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.leaves('w', "w"), "answers nothing", "dropped, though it waited");
        assert!(!trace.batch.is_held());
    }

    /// The review of ee84f42a: a leave and a join again of a thread taken in together drop what
    /// was asked there after the join as well - the leave holds for the whole batch. Rare: the
    /// join has to follow the leave as the agent reads it, both reaching it in one batch.
    #[test]
    fn a_join_in_the_batch_of_the_leave_drops_what_was_asked_after_it() {
        let mut trace = Trace::new();
        let mut taken = trace.taken(Some("t2"), &[], None);
        let left = trace.thread('t');
        taken.left.insert(left);
        assert_eq!(trace.take(taken, ""), "answers nothing");
        assert!(!trace.batch.is_held());
    }

    /// Issue 602, the review of 681a96fb: what was asked in a thread the agent left is no longer
    /// answered - held, or in the batch it left the thread in.
    #[test]
    fn what_was_asked_in_a_thread_left_is_dropped_also_where_held() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("t1"), Some("t2"), ""), "carries out t2");
        assert_eq!(trace.leaves('t', ""), "answers a1");
        assert!(!trace.batch.is_held(), "nothing of t left");
    }
}
