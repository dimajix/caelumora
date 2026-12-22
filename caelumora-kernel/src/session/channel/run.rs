//! The run loop of a channel: starting and stopping its actors, admitting, routing, recording and
//! appending to the history what they send.

use super::actors::ChannelActor;
use super::door::Admitted;
use super::inbox::{Behind, CAPACITY};
use super::running::{Leaving, RunningActors, TaskEnded};
use super::{ChannelError, ChannelLoop, ChannelLoopChange, Request, TakenIn, ThreadChange};
use crate::session::actor::ChannelAnswering;
use crate::session::channel::Announcements;
use crate::session::moderator::Routing;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use caelumora_api::actor::Answering;
use caelumora_api::logging::envelope_span;
use caelumora_domain::actor::{
    ActorEvent, ActorId, Envelope, Rejection, RequestReason, RetryTarget, SentBy,
};
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::history::{Audience, Heard, Reader, Recorded, Takes};
use caelumora_domain::security::{Refused, SecurityAttributes};
use caelumora_domain::store::{StoreResultExt, Stored};
use caelumora_domain::user::UserId;
use caelumora_security::{
    AccessQuestions, ActionType, Enforcement, SecurityContext, Verb, APPROVE, READ_CONTEXT,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::convert::Infallible;
use std::sync::{self, Arc, Weak};
use tokio::sync::mpsc;
use tokio::sync::mpsc::Sender;
use tokio::sync::oneshot;
use tracing::{debug, info, trace, warn, Instrument};

/// How many envelopes the actors of a channel may have sent it that it has yet to take: whoever
/// sends one more waits until it takes them (issue 626).
const INPUT_CAPACITY: usize = 100;

/// `first` and what was queued behind it as it was taken, to be handled one after the other (issue
/// 626): each envelope taken in by the last one taken of its sender if it is the next piece of the
/// same partial message (`Envelope::absorb`), so that the pieces sent while the channel was busy
/// are admitted, routed and delivered as one. Each sender's envelopes keep their order; between
/// senders, a piece moves ahead of what another sent before it, which it does not depend on. What
/// arrives while they are taken waits for the next round.
fn taken_together(first: Envelope, queue: &mut mpsc::Receiver<Envelope>) -> Vec<Envelope> {
    let mut taken = vec![first];
    for _ in 0..queue.len() {
        let Ok(next) = queue.try_recv() else { break };
        let sender = next.context.sender_id;
        let last = taken.iter_mut().rev().find(|envelope| envelope.context.sender_id == sender);
        if !last.is_some_and(|last| last.absorb(&next)) {
            taken.push(next);
        }
    }
    taken
}

/// Logs that `run` stopped, however its task ends - aborted, as it is (issue 593).
struct EndOfRun<'a>(&'a ChannelLoop);

impl Drop for EndOfRun<'_> {
    fn drop(&mut self) {
        info!("Channel {}/{} stopped", self.0.channel.name(), self.0.id);
    }
}

impl ChannelLoop {
    /// Runs the channel - starts and ends its actors, routes what they say - until its task is
    /// aborted, as its session stops or it is deleted. Empty, it runs on, for whoever comes in
    /// (issue 593).
    ///
    /// # Errors
    /// If it ran already: it runs once.
    pub async fn run(&self) -> Result<Infallible> {
        let taken = self.requests_rx.lock().unwrap_or_else(sync::PoisonError::into_inner).take();
        let mut requests_rx = taken.ok_or_else(|| anyhow!("Channel {} ran already", self.id))?;
        info!("Channel {}/{} is starting", self.channel.name(), self.id);
        let _end = EndOfRun(self);
        let (event_tx, mut event_rx) = mpsc::channel(INPUT_CAPACITY);
        let mut running = self.running_actors(event_tx);
        // The actors taken in before it ran - as the channel was built, and
        // the founders of a channel just created (issue 420) - are started,
        // and who joined announced, before anything is routed: what one of
        // them says must come after the joins of all who hear it.
        while let Ok(request) = requests_rx.try_recv() {
            self.apply_change(request, &mut running).await;
        }

        loop {
            tokio::select! {
                // Events before changes and ended tasks (issues 171, 262):
                // what a removed actor sent before it ended is routed before
                // its removal is announced, and before an actor that joins
                // under its id starts.
                biased;
                // Never closed: `running` keeps a sender for the actors joining later.
                Some(event) = event_rx.recv() => {
                    for event in taken_together(event, &mut event_rx) {
                        self.handle_actor_event(event, &running).await;
                    }
                }
                Some(request) = requests_rx.recv() => {
                    self.apply_change(request, &mut running).await;
                }
                // Finished tasks are dropped as they end - a removed actor's with its removal
                // announced (issue 262). The last one gone, the channel runs on, empty (issue 593).
                ended = running.next_ended() => self.task_ended(ended, &running).await,
            }
        }
    }

    /// The tasks of the actors `run` runs (`RunningActors`), none yet: what they send goes to
    /// `output`, and an inbox opened behind the history's end reads on from the channel.
    fn running_actors(&self, output: Sender<Envelope>) -> RunningActors {
        let behind: Weak<dyn Behind> = match self.runtime.channel_loop() {
            Some(channel) => {
                let channel: Arc<dyn Behind> = channel;
                Arc::downgrade(&channel)
            }
            None => Weak::<ChannelLoop>::new(),
        };
        RunningActors::new(self.id, output, behind)
    }

    /// Lets `id` go on behalf of `remover` (`ChannelLoopChange::Remove`): its actor, if one runs,
    /// ended and taken out of the channel (`drop_actor`), its leave announced once its task has
    /// ended, in every thread it takes part in; without an actor but attending the history - left
    /// out as the channel started (issue 590) -, its leave announced at once; nothing otherwise.
    /// `carried_out` answered once its leave is announced.
    async fn remove(
        &self,
        id: ActorId,
        remover: SecurityContext,
        carried_out: oneshot::Sender<()>,
        running: &mut RunningActors,
    ) {
        let left = match self.drop_running(id) {
            Some(name) => Some(name),
            None if self.attending().await.contains_key(&id) => Some(self.name_of(id).await),
            None => None,
        };
        match left {
            Some(name) => self.leave_with(id, name, remover, carried_out, running).await,
            None => {
                let _ = carried_out.send(());
            }
        }
    }

    /// Takes the leave of `id`, called `name`, on behalf of `remover`: announced once its actor's
    /// task has ended - at once without one -, in every thread it has a membership in then,
    /// `carried_out` answered then.
    async fn leave_with(
        &self,
        id: ActorId,
        name: String,
        remover: SecurityContext,
        carried_out: oneshot::Sender<()>,
        running: &mut RunningActors,
    ) {
        let until = self.state.read(|state| state.history().end()).await;
        let carried_out = vec![carried_out];
        let leaving = Leaving { remover, name, until, carried_out };
        self.take_leave(id, leaving, running).await;
    }

    /// Starts an actor taken in, as the channel was built or as someone joined, or stops one that
    /// left (issue 46); records a thread opened, or closes one (issue 557) - whoever closes it
    /// holds it, so that nobody is still leaving it; ends every actor (`end`); answers `request`
    /// once it carried its change out (issue 593).
    async fn apply_change(&self, request: Request, running: &mut RunningActors) {
        let Request { change, carried_out } = request;
        match change {
            ChannelLoopChange::Start(started, taken_in, from, joined) => {
                // Taken into the channel here (issue 659) - whoever removes it again is handed to
                // `run` after it -, or before `run` ran, and removed again meanwhile: never started
                // then (`TakenIn::Already`).
                let id = started.actor.id();
                let starts = match taken_in {
                    TakenIn::ByRun => {
                        self.follow_memberships(&started, joined.is_some()).await;
                        self.take_in_actor(&started);
                        true
                    }
                    TakenIn::Already => self.actors.holds(&started.actor),
                };
                // Its old actor has ended - whoever let it go waited for that, holding the
                // participant (`left`) - but its task's end may not have been seen yet: the
                // removal is announced before anything of the new actor (issue 262).
                if let Some(old) = running.take_left(id) {
                    self.task_ended(old, running).await;
                }
                // Who joined is recorded before the newcomer runs, in each thread it takes part in
                // (issue 602), so that its join - and with it where its view of the history
                // begins - is recorded before it reads (issue 223); also if it was removed again
                // before it got to run: it was added, and its removal follows. With what it was
                // given of the history (`ChannelStateController::join`). An actor that starts
                // again with its channel joins nothing, but one listed without a membership
                // (`ChannelLoop::start_member`, issue 659).
                let end = self.state.read(|state| state.history().end()).await;
                if let Some(adder) = &joined {
                    let threads = BTreeSet::clone(&started.threads.load());
                    let by = self
                        .directory
                        .answering(&self.channel(), adder, ThreadId::line(self.id))
                        .await;
                    let name = started.actor.name().to_string();
                    let announced = self.state.join(id, name, &threads, from, &by).await;
                    self.deliver_announced(announced, running).await;
                }
                if starts {
                    let heard = Self::opening(
                        started.actor.heard().await,
                        joined.is_some().then(|| from.unwrap_or(end)),
                        end,
                    );
                    // Read again: the join recorded above moved the history's end.
                    let after_join = self.state.read(|state| state.history().end()).await;
                    running.start(Arc::clone(&started.actor), heard, after_join);
                }
                let _ = carried_out.send(());
            }
            ChannelLoopChange::Remove(id, remover) => {
                self.remove(id, remover, carried_out, running).await;
            }
            ChannelLoopChange::Leave(id, name, remover) => {
                self.leave_with(id, name, remover, carried_out, running).await;
            }
            ChannelLoopChange::Mentions(renamed) => {
                let renamed = renamed.as_ref().map(|(id, name)| (*id, name));
                self.actors.rename(renamed, &self.channel());
                let _ = carried_out.send(());
            }
            ChannelLoopChange::Thread(id, name, thread, change, by) => {
                if self.change_thread(id, name, thread, change, by, running).await {
                    let _ = carried_out.send(());
                }
            }
            ChannelLoopChange::DrawIn(thread, drawn, by) => {
                self.draw_in(thread, drawn, &by, running).await;
                let _ = carried_out.send(());
            }
            // Every actor that runs is waited for, told by whoever asked
            // (`ChannelLoop::end_actors`): until each has ended, what it sends is taken and routed
            // (`handle_actor_event`), before its task's end is seen.
            ChannelLoopChange::End => running.end_all(carried_out),
            // A thread opened or closed (issue 557) is of the whole channel: recorded among its
            // threads by its state, and announced in its line.
            ChannelLoopChange::Open(thread, opening, opened, by) => {
                self.take_in_thread(thread, &opened);
                let announcing =
                    self.directory.answering(&self.channel(), &by, ThreadId::line(self.id)).await;
                let opened = self.state.open(thread, opening, &announcing).await;
                self.deliver_announced(opened, running).await;
                let _ = carried_out.send(());
            }
            // Its delegate goes as it is closed (issue 557): it has nothing more to give, and what
            // was open is dropped. Answered either way; left open while someone takes part, whom
            // it drew in since closing it was asked (issue 602).
            ChannelLoopChange::Close(thread, by) => {
                if !self.runs_anyone_in(thread, &[]) {
                    self.let_delegate_go(thread, running);
                    self.close(thread, by, running).await;
                }
                let _ = carried_out.send(());
            }
            // Of the whole channel, announced in its line (issue 650).
            ChannelLoopChange::Fit(classification) => {
                let fitted = self.state.fit(&classification).await;
                self.deliver_announced(fitted, running).await;
                let _ = carried_out.send(());
            }
            // Answered only if the brief was taken (issue 598): the delegating caller asks why not.
            ChannelLoopChange::Delegate(thread, delegation, by) => {
                if self.hand_to_delegate(thread, delegation, by, running).await {
                    let _ = carried_out.send(());
                }
            }
        }
    }

    /// Has `id` leave as `leaving` says (`ChannelLoopChange::Leave`): its actor, told to end
    /// (`Actor::end`), ends its task itself, aborted only if it does not (`RunningActors::leave`).
    /// It keeps running until then: what it sends is taken (`handle_actor_event`), and the removal
    /// is announced once its task has ended (issue 262); no moderator asks it any more since it was
    /// taken out of the channel (`drop_running`). An actor never started has nothing to say:
    /// announced at once.
    async fn take_leave(&self, id: ActorId, leaving: Leaving, running: &mut RunningActors) {
        if let Some(leaving) = running.leave(id, leaving) {
            self.announce_removal(id, leaving, running).await;
        }
    }

    /// Has `id`, called `name`, take part in `thread`, or no longer, as `change` says, on behalf of
    /// `by` (issue 602): its join or its leave recorded there by the channel's state, as its
    /// memberships allow it (`ChannelStateController::join_thread`, `leave_thread`), in the name of
    /// `by`'s caller, and its actor, if one runs, following it (`take_part`) - between the events
    /// `run` routes, so that what is delivered to it of the thread and its attendance there begin
    /// and end at one point. Whether it takes part there so now - nothing is recorded for one that
    /// did already, drawn in or let go meanwhile, which its actor follows all the same; `false` for
    /// a change the state refuses: a join into a thread closed.
    async fn change_thread(
        &self,
        id: ActorId,
        name: String,
        thread: ThreadId,
        change: ThreadChange,
        by: SecurityContext,
        running: &RunningActors,
    ) -> bool {
        let by = self.directory.answering(&self.channel(), &by, thread).await;
        let recorded = match change {
            ThreadChange::Joins { several } => {
                self.state.join_thread(id, name, thread, several, &by).await
            }
            ThreadChange::Leaves => self.state.leave_thread(id, name, thread, &by).await,
        };
        match recorded {
            Ok(announced) => {
                self.take_part(id, thread, change);
                self.deliver_announced(announced, running).await;
                true
            }
            Err(ChannelError::AlreadyInThread { .. } | ChannelError::NotInThread { .. }) => {
                self.take_part(id, thread, change);
                true
            }
            Err(e) => {
                warn!("{} cannot change in thread {} of channel {}: {}", id, thread, self.id, e);
                false
            }
        }
    }

    /// Has `started`, an actor of a participant taken in to start again, not joining (`joining`),
    /// take part where its memberships go on as `run` starts it, as the channel's state holds them
    /// (issue 659): a thread may have drawn it in since its start was handed to `run`, while it had
    /// no actor yet. Nothing for one without a membership, a thread's delegate or an internal
    /// actor, whose threads were fixed as it was taken in.
    async fn follow_memberships(&self, started: &ChannelActor, joining: bool) {
        if joining {
            return;
        }
        let id = started.actor.id();
        let memberships = self.state.read(|state| state.attendance().memberships(id)).await;
        if !memberships.is_empty() {
            let threads = self.taking_part(&memberships.into_keys().collect());
            started.threads.store(Arc::new(threads));
        }
    }

    /// What `participant` is called as the channel announces where it takes part: as its actor is
    /// named, where one is taken in, else as the channel names whoever it speaks of (`name_of`).
    pub(super) async fn participant_name(&self, participant: ActorId) -> String {
        let named = self.actors.get(participant).map(|it| it.actor.name().to_string());
        match named {
            Some(name) => name,
            None => self.name_of(participant).await,
        }
    }

    /// Takes into `thread` whoever of `drawn` it draws in (issue 602), on behalf of `by`, as the
    /// channel's state says (`ChannelStateController::draws_in`): where its circle is open, each
    /// whom the channel lists, who takes part there not yet, may take part in several threads
    /// (`ResolvedParticipant::takes_part_in_several_threads`) and takes part in a thread whose
    /// circle is open, its join announced in the name of `by`'s caller (`change_thread`) - also,
    /// drawn in as the author of the message a thread is opened at, one whose actor does not run,
    /// as a channel that does not run draws them in (issue 659); not one whose actor is leaving,
    /// nor one that no longer exists, resting in the channel. Asks nothing: what draws them in -
    /// something said there, its opening - was asked already.
    async fn draw_in(
        &self,
        thread: ThreadId,
        drawn: Vec<ActorId>,
        by: &SecurityContext,
        running: &RunningActors,
    ) {
        for id in drawn {
            // One leaving would leave again at once.
            if running.is_leaving(id) {
                continue;
            }
            let taken_in = self.actors.get(id);
            let resolved = match &taken_in {
                Some(drawn) => drawn.participant.clone(),
                None => {
                    let channel = self.channel();
                    let Some(listed) = channel.participants.iter().find(|p| p.actor_id() == id)
                    else {
                        continue;
                    };
                    match self.resolve(listed).await {
                        Ok(Some(resolved)) => resolved,
                        Ok(None) => continue,
                        Err(e) => {
                            let channel = self.id;
                            warn!(
                                "Cannot draw {} into thread {} of channel {}: {:#}",
                                id, thread, channel, e
                            );
                            continue;
                        }
                    }
                }
            };
            let several = resolved.takes_part_in_several_threads(&self.agent_kinds);
            if !self.state.draws_in(id, thread, several).await {
                continue;
            }
            let name = self.participant_name(id).await;
            let joins = ThreadChange::Joins { several };
            self.change_thread(id, name, thread, joins, by.clone(), running).await;
        }
    }

    /// Takes in that the task of `ended` has ended: its removal announced if it was leaving (issue
    /// 262), and whoever waits for it to end with others answered once the last has, as `ended` is
    /// dropped (`TaskEnded`).
    async fn task_ended(&self, mut ended: TaskEnded, running: &RunningActors) {
        if let Some(leaving) = ended.leaving.take() {
            self.announce_removal(ended.id, leaving, running).await;
        }
    }

    /// Closes `thread` on behalf of `by` (issue 557): recorded closed among the channel's threads
    /// by its state, no longer held, and announced in the line in its name. Whoever closes it holds
    /// it (`session::procedure::thread::Close`), as letting someone go from it does until they have
    /// left: what they still sent until their task ended entered it, and their leave is
    /// recorded there.
    async fn close(&self, thread: ThreadId, by: SecurityContext, running: &RunningActors) {
        let announcing =
            self.directory.answering(&self.channel(), &by, ThreadId::line(self.id)).await;
        let closed = self.state.close(thread, &announcing).await;
        self.threads.rcu(|threads| {
            let mut threads = HashMap::clone(threads);
            threads.remove(&thread);
            threads
        });
        if let Some(closed) = closed {
            self.deliver_announced(closed, running).await;
        }
    }

    /// Announces that `participant` left as `leaving` says - called its name, in the name of its
    /// remover's caller (`ParticipantLeft`, issue 162), in each of its threads (issues 557, 602) -
    /// between the events `run` routes, once the participant's task has ended: what it sent before
    /// is in the channel, nothing of it follows (issue 262). Nothing was delivered to it from the
    /// position `until` on (issue 417). Whoever asked for the leave is answered then (issue 593).
    /// The leave told where it counts as joined (`joined_in`) is the leave of the channel
    /// (`ParticipantLeft::out_of_channel`, issue 603).
    async fn announce_removal(
        &self,
        participant: ActorId,
        leaving: Leaving,
        running: &RunningActors,
    ) {
        let Leaving { remover, name, until, carried_out, .. } = leaving;
        let by = self.directory.answering(&self.channel(), &remover, ThreadId::line(self.id)).await;
        let announced = self.state.leave(participant, name, until, &by).await;
        self.deliver_announced(announced, running).await;
        for asked in carried_out {
            let _ = asked.send(());
        }
    }

    /// What `actor` is called, as the channel names whoever it announces something in the name of
    /// (`ActorDirectory::named`).
    pub(super) async fn name_of(&self, actor: ActorId) -> String {
        self.directory.named(actor).await
    }

    /// Delivers what a change of who takes part recorded (`ChannelStateController::join`, `leave`,
    /// `join_thread`, `leave_thread`, issue 659): the delegates of the delegations it moved on
    /// follow them, and each announcement - the channel's own word, which no actor may say
    /// (`SentBy::Channel`) - goes as it was recorded (`deliver_announcement`).
    async fn deliver_announced(
        &self,
        Announcements { announced, moved, stored }: Announcements,
        running: &RunningActors,
    ) {
        if let Err(e) = stored {
            warn!("Cannot store the state of channel {}: {}", self.id, e);
        }
        for (thread, delegation) in &moved {
            self.sync_delegate(*thread, delegation);
        }
        for announcement in announced {
            debug!("Announcing {}", announcement.describe());
            self.deliver_announcement(announcement, running).await;
        }
    }

    /// Delivers `announcement`, the channel's own word, recorded at the position it carries, to
    /// whom its recipients name (`Envelope::recipients`), without its thread's moderator: a
    /// moderator routes what an actor sends into the channel, and what the channel says itself
    /// goes as it is recorded, as a reader of the history is given it (issue 658).
    pub(super) async fn deliver_announcement(
        &self,
        announcement: Envelope,
        running: &RunningActors,
    ) {
        let position = announcement.context.position;
        self.route_event(running, announcement, Routing::default(), position).await;
    }

    async fn handle_actor_event(&self, event: Envelope, running: &RunningActors) {
        // An actor that was removed still finishes the step it was in and ends its turn: what it
        // sends until its task has ended enters the channel as its own (issue 262); what arrives
        // after that - its task aborted - does not (issue 162). Its sender is the actor's own: its
        // `OriginEventSender` passes on nothing else (issue 228).
        if !running.runs(event.context.sender_id) {
            debug!("Dropped {}: its sender left channel {}", event.describe(), self.id);
            return;
        }
        let span = envelope_span(&event.context, event.event.kind());
        self.process_envelope(event, running).instrument(span).await;
    }

    async fn process_envelope(&self, event: Envelope, running: &RunningActors) {
        match event.event {
            // One per streamed chunk: far finer than per message.
            ActorEvent::PartialMessageGenerated(_) => {
                trace!("Received {}", event.describe())
            }
            _ => debug!("Received {}", event.describe()),
        }
        // The full envelope carries message content: trace level only.
        trace!("Envelope: {:?}", event);
        let has_turns = running.has_turns(event.context.sender_id);
        match self.admit(event, has_turns).await {
            Ok(admitted) => self.enter(admitted, running).await,
            Err(refused) => {
                let (event, reason) = *refused;
                self.follow_refused(&event).await;
                self.reject(&event, reason, running).await;
            }
        }
    }

    /// Lets `admitted` enter the channel, in the context of its sender as the channel built it to
    /// admit the event: whoever it draws into its thread taken in there (issue 602) - of a message
    /// heard, whoever says it if of no turn, and whom it mentions by name (`draw_in`) -, then
    /// recorded and routed (`record_and_route`).
    async fn enter(&self, admitted: Admitted, running: &RunningActors) {
        let (event, context) = (admitted.envelope(), admitted.context());
        // Their joins come before what draws them in, which they hear so - a message heard. A
        // message of a turn draws in no speaker: the turn runs where its agent takes part, or is
        // what remains of a turn cancelled as it was let go from the thread, which would draw it
        // back. Whom it mentions by name it draws in, not everyone a group handle addresses.
        if let ActorEvent::CompleteMessageGenerated(said) = &event.event {
            if said.is_heard() {
                let speaker = said.turn_id.is_none().then_some(event.context.sender_id);
                let drawn = speaker.into_iter().chain(said.mentions.iter().copied()).collect();
                self.draw_in(event.context.thread_id, drawn, context, running).await;
            }
        }
        self.record_and_route(admitted, running).await;
    }

    /// Records `admitted` and routes it by the thread it happens in (issue 557), which the door
    /// made sure the channel has - dropped, unrecorded, if it has not -, its moderator asked in the
    /// context of its sender, as the channel built it to admit the event (issue 516). What the
    /// channel says itself is never admitted, and goes without a moderator
    /// (`deliver_announcement`). What its sender's owner alone sees is recorded with it, and given
    /// to nobody else (issue 417): the moderator decides on what everybody may see of it, and each
    /// recipient is given it as a reader of the history would be (`route_event`, issue 651); of an
    /// event with nothing left to show, its entry went to nobody - but where someone is given
    /// something of it all the same (`ActorEvent::is_seen_by_others`) - whoever may read the
    /// sender's context, the person whose call it carries (issues 628, 630, 645) -: then it went
    /// where the rule sends it, no moderator asked, so that a read of the history gives them what
    /// was delivered live (`Recorded::seen_by`).
    ///
    /// An answer under way asked for again (issue 235) has its turn ended first, so that the agent
    /// finds it given up as it takes the request in, and only if it is still the turn under way. A
    /// turn given up already is asked for as it is, if it is the agent's last (issue 259).
    /// Otherwise there is nothing to answer again - the turn ended since the door admitted the
    /// request, having asked whether it could be answered again (issue 567) -, and the request is
    /// dropped, unrecorded: its users see the answer end, and what is not delivered is not
    /// recorded, so that the history never delivers it either (issue 223).
    async fn record_and_route(&self, admitted: Admitted, running: &RunningActors) {
        let event = admitted.envelope();
        let Some(thread) = self.thread(event.context.thread_id) else {
            warn!(
                "Dropped {}: the channel has no thread {}",
                event.describe(),
                event.context.thread_id
            );
            return;
        };
        if let ActorEvent::RetryRequested { target: RetryTarget::Turn(turn), author } = &event.event
        {
            let interrupted = self
                .actor(*author)
                .is_some_and(|actor| actor.turns().is_some_and(|turns| turns.retry_turn(*turn)));
            let thread = event.context.thread_id;
            if !interrupted && !self.given_up_last(*author, *turn, thread).await {
                warn!(
                    to = %author,
                    "Dropped {}: turn {} is neither under way nor the last given up",
                    event.describe(),
                    turn
                );
                return;
            }
        }
        let routing = thread.route(&admitted).await;
        let event = admitted.into_envelope();
        let audience = match &routing {
            Some(routing) => routing.audience.clone(),
            None if event.event.is_seen_by_others() => Routing::default().audience,
            None => Audience::Only(Vec::new()),
        };
        let position = self.append_history(&event, audience).await;
        self.route_event(running, event, routing.unwrap_or_default(), position).await;
    }

    /// The users taking part who may read the context of the sender of `event`, where it says a
    /// message with a part only its owner sees (`Message::has_owners_parts`, `ReadContextAgent`,
    /// issues 628, 630, 651), each asked in their own context as the channel knows it, on the
    /// system's word - the channel asks whom to deliver to on its own, as the approver asks whom to
    /// count (`may_approve`): as asked at the first such message of the same turn
    /// (`context_readers`), else asked now and kept for the turn. None for an event without such a
    /// message, a sender that is no agent, or one not read.
    async fn context_readers_of(&self, event: &Envelope) -> HashSet<ActorId> {
        let messages = event.event.messages();
        if !messages.iter().any(|message| message.has_owners_parts()) {
            return HashSet::new();
        }
        let sender = event.context.sender_id;
        let turn = messages.first().and_then(|message| message.turn_id);
        if let Some((asked_in, readers)) = self.context_readers.load().get(&sender) {
            if *asked_in == turn {
                return readers.clone();
            }
        }
        let ActorId::Agent(agent) = sender else { return HashSet::new() };
        let system = SecurityContext::system();
        let found = self.agents.controller(&system, agent).await.optional();
        let attributes = match found {
            Ok(Some(found)) => found.security_attributes(),
            // Deleted while its messages still arrive, until the channel stops its actor.
            Ok(None) => {
                debug!("The agent {agent} is read by no context: it does not exist");
                return HashSet::new();
            }
            Err(e) => {
                warn!("Whose context the agent {agent} is read by could not be asked: {e}");
                return HashSet::new();
            }
        };
        let policy = self.policies.access_policy();
        let mut readers = HashSet::new();
        for user in self.participant_ids().into_iter().filter(|id| matches!(id, ActorId::User(_))) {
            let context = self.security_context_of(user, ActorId::System);
            if policy.may::<Agent>(&context, Verb::Custom(&READ_CONTEXT), &attributes).await {
                readers.insert(user);
            }
        }
        self.context_readers.rcu(|known| {
            let mut known = HashMap::clone(known);
            known.insert(sender, (turn, readers.clone()));
            known
        });
        readers
    }

    /// The agents among `agents` whose context the user `reader` may read
    /// (`ReadContextAgent`, issue 630), asked in its context as the channel knows it, on the
    /// system's word as `context_readers_of` asks it, with the rights as they are now: what it
    /// reads the history with (`Reader::Participant`). On the system's word, unlike a read of the
    /// history (`ChannelView::contexts_read`), which is the viewer's own act: what the inbox is
    /// delivered the channel decides on its own. None of an agent whose attributes cannot be read,
    /// a deleted one among them once this instance took its deletion in.
    async fn contexts_read_by(
        &self,
        reader: ActorId,
        agents: BTreeSet<AgentId>,
    ) -> BTreeSet<AgentId> {
        let mut contexts = BTreeSet::new();
        let context = self.security_context_of(reader, ActorId::System);
        let policy = self.policies.access_policy();
        for agent in agents {
            let system = SecurityContext::system();
            let found = self.agents.controller(&system, agent).await;
            let attributes = match found.map(|agent| agent.security_attributes()) {
                Ok(attributes) => attributes,
                Err(e) => {
                    debug!("Whether the context of agent {agent} is read could not be asked: {e}");
                    continue;
                }
            };
            if policy.may::<Agent>(&context, Verb::Custom(&READ_CONTEXT), &attributes).await {
                contexts.insert(agent);
            }
        }
        contexts
    }

    /// Where the inbox of an actor opens (issue 223) in a history that ended
    /// at `end` before its join was announced: where it stands as it kept it
    /// (`kept`, `Actor::heard`), or, as it joins, where its view begins
    /// (`joins_at`) if that lies after - what it heard before is in its
    /// transcript already (issue 387). An actor that keeps nothing opens at
    /// `end`, and so reads its own join alone.
    fn opening(kept: Option<Heard>, joins_at: Option<Position>, end: Position) -> Heard {
        match (kept, joins_at) {
            (Some(kept), Some(view)) if kept.next() < view => Heard::at(view),
            (Some(kept), _) => kept,
            (None, _) => Heard::at(end),
        }
    }

    /// Stamps `envelope` as the channel delivers it, live or read from the
    /// history (issue 223): in the channel and its session, one step deeper
    /// in its span than what it was delivered of.
    fn stamp(&self, envelope: &mut Envelope) {
        envelope.context.channel_id = self.id;
        envelope.context.session_id = self.session_id;
        envelope.context.span_depth += 1;
    }

    /// The security context of `sender` as the channel knows it now, for the initiator
    /// `initiator` (issue 516): what its envelopes are admitted and routed in, live and read back
    /// from the history alike (issue 223) - never what the sender says of itself. A user's own; an
    /// agent's with its owner's rights and roles as the controllers hold them, limited by its
    /// personality (`ResolvedParticipant::context_in`); the approver's its own, answered for by the
    /// owner of its channel (issue 341); one without rights if the sender takes no part, or is
    /// none - the channel, the system. The initiator is the one the event names.
    pub(super) fn security_context_of(
        &self,
        sender: ActorId,
        initiator: ActorId,
    ) -> SecurityContext {
        match self.actors.get(sender) {
            Some(actor) => actor.participant.context_in(&self.channel.load(), initiator),
            None => {
                SecurityContext { initiator_id: initiator, ..SecurityContext::new(ActorId::None) }
            }
        }
    }

    /// The context of `participant` acting for itself, as the channel knows it now
    /// (`security_context_of`), as the channel admits what they send: whether an answer of theirs
    /// to an approval counts (`require_approver`, issue 567).
    fn context_of(&self, participant: ActorId) -> SecurityContext {
        self.security_context_of(participant, participant)
    }

    /// Whether `user` may approve the calls of the agent that has `agent` attributes
    /// (`ApproveAgent`, issue 14), asked in their context as the channel admits what they send
    /// (`security_context_of`, issue 567), on the word of `initiator` - their own where they act,
    /// the system's where the approver asks whom to count on its own: who answers for the agent
    /// here - a person, never an agent. What the approver counts as approvers and what a person's
    /// invocation is taken as their agreement by (issue 645) alike.
    pub(crate) async fn may_approve(
        &self,
        user: UserId,
        agent: &SecurityAttributes,
        initiator: ActorId,
    ) -> bool {
        let context = self.security_context_of(ActorId::User(user), initiator);
        self.policies.access_policy().may::<Agent>(&context, Verb::Custom(&APPROVE), agent).await
    }

    /// That `user` may approve the calls of the agent that has `agent` attributes, as
    /// `may_approve` asks it, for an act of theirs that refuses them otherwise - their answer to an
    /// approval request: `Err` with `refusal` of what was refused where not
    /// (`Enforcement::require`).
    pub(crate) async fn require_approver<E: Send>(
        &self,
        user: UserId,
        agent: &SecurityAttributes,
        refusal: impl FnOnce(Refused) -> E + Send,
    ) -> Result<(), E> {
        let approving = ActionType::custom(Agent::KIND, &APPROVE, agent);
        let context = self.context_of(ActorId::User(user));
        self.policies.access_policy().require(&context, approving, refusal).await
    }

    /// Tells the sender of `event`, which the channel did not let in, why (`EventRejected`, issue
    /// 304) - it alone, in the channel's name, in the thread of `event` (issue 557); not one that
    /// left, whose inbox is closed. The notice is recorded, to the sender alone, so that it is
    /// shown after a reload (issue 417); what was rejected entered nothing and is not. Of an event
    /// naming a thread the channel does not have, the notice is recorded in that thread, and
    /// reaches its sender all the same: by name.
    async fn reject(&self, event: &Envelope, reason: Rejection, running: &RunningActors) {
        warn!("Dropped {}: {}", event.describe(), reason);
        let sender = event.context.sender_id;
        if !running.delivers_to(sender) {
            return;
        }
        let mut envelope = Answering::in_channel(
            self.session_id,
            self.id,
            ActorId::System.to_string(),
            &SecurityContext::system(),
        )
        .replying_to(&event.context)
        .envelope(event.rejection(reason));
        envelope.context.position =
            self.append_history(&envelope, Audience::Only(vec![sender])).await;
        running.deliver([(sender, envelope)]);
    }

    /// Delivers `event`, as it was recorded at `position`, as `routing` decided - the moderator's
    /// of what an actor sent, the rule's (`Routing::default`, `Envelope::recipients`) of what the
    /// channel says itself (`deliver_announcement`) and of what an actor sent of which nothing is
    /// published, no moderator asked, which decides on what everybody may see alone. Each recipient
    /// is given what it sees of it (`deliveries`): the readers of its sender's context as far as
    /// the owner sees (`context_readers_of`, issues 628, 630), the person whose call it carries
    /// that call whole (issue 645), everybody else what is published - nothing where nothing of it
    /// is theirs.
    async fn route_event(
        &self,
        running: &RunningActors,
        event: Envelope,
        routing: Routing,
        position: Option<Position>,
    ) {
        // Asked for by an actor - a user's actor asks with every message it
        // sends (issue 90); the channel does not decide by itself.
        if matches!(event.event, ActorEvent::WakeupRequested) {
            self.wake(Some(event.context.thread_id));
        }
        // A person's nudge is deliberate, as `wakeup_actor` is (issue 278), and so is a person's
        // request to answer again (issue 567): the thread it names is quiet no longer (issues 557,
        // 602), so that the request is delivered, and whom it asks is woken with it, alone
        // (`route_event_impl`). Of a person alone, though agents nudge and ask again as persons do
        // (issue 649): what a person cancelled only a person takes up again. In a quiet thread no
        // agent runs - but in the call turn of a person's operation, delivered there too -, so
        // that an agent's request there is mostly what remains of a turn the cancel raced, which
        // asks no agent, as anything else of it - a user it names is asked, as in any quiet thread;
        // one from a call turn does not end the quiet either, where the person can nudge
        // themselves.
        let deliberate = matches!(
            event.event,
            ActorEvent::NudgeRequested { .. } | ActorEvent::RetryRequested { .. }
        );
        if deliberate && matches!(event.context.sender_id, ActorId::User(_)) {
            self.end_quiet(event.context.thread_id);
        }

        self.route_event_impl(running, &event, routing, position).await;
        #[cfg(any(test, feature = "test-support"))]
        if let Some(shown) = event.published() {
            let _ = self.observed.send(shown);
        }
    }

    /// Delivers `event`, as it was recorded at `position`, as `routing` decided, each recipient
    /// given what it sees of it (`deliveries`).
    async fn route_event_impl(
        &self,
        running: &RunningActors,
        event: &Envelope,
        routing: Routing,
        position: Option<Position>,
    ) {
        // Whether its thread is quiet after a cancel (issue 557). A brief was let in only into a
        // thread that was not, and asks its recipient as decided then: a cancel meanwhile would
        // leave it given and never asked, its giver waiting for nothing.
        let thread = event.context.thread_id;
        let quiet = !event.is_brief() && self.is_quiet(thread);
        let decision = self.deliveries(event, routing, position, quiet).await;

        // Whom the moderator asks to respond is woken first, before anything
        // of the decision is delivered: a sleeping agent ignores a
        // `ResponseRequested`, and one that took in the message still asleep
        // would ignore the request that follows it. Since the policies never
        // choose a sleeping agent (`actor_candidates`), only the agents a
        // message mentions are woken this way (issue 45). A quiet thread
        // asks no agent, and so wakes nobody.
        if !quiet {
            let actors = self.actors.snapshot();
            let asked = decision.iter().filter(|(target_id, route)| {
                *target_id != event.context.sender_id
                    && matches!(
                        route.event,
                        ActorEvent::ResponseRequested { .. } | ActorEvent::RetryRequested { .. }
                    )
            });
            for (target_id, _) in asked {
                if let Some(turns) = actors.get(target_id).and_then(|asked| asked.actor.turns()) {
                    turns.wakeup();
                }
            }
        }

        // Do not propagate message to sender again - unless the moderator sends something of its
        // own in another name, e.g. a `ChainCutOff` to the agent whose chain it cut off (issue
        // 200), or the channel announces something in the sender's name, which it did not send
        // itself (issue 408).
        let sender = event.context.sender_id;
        let to_others = |(target_id, route): &(ActorId, Envelope)| {
            *target_id != sender
                || route.context.sender_id != sender
                || event.event.sent_by() == SentBy::Channel
        };
        running.deliver(decision.into_iter().filter(to_others));
    }

    /// What the channel delivers of `event`, recorded at `position`, as `routing` decided (issue
    /// 418), each envelope built here, stamped with the position of its entry (issue 417) and as
    /// everything is that the channel delivers (`stamp`, issue 223): the event as each is given it
    /// (`Reader::given`, issue 651), those that may read its sender's context
    /// (`context_readers_of`) as its readers, to
    /// whom it goes among the actors (`Envelope::recipients`) or whom the moderator named - none
    /// that is given nothing of it -; each
    /// notice of the moderator's to whom it names, in the system's name; and the requests to
    /// respond, in the event's context, with the hops it counted: one for each reason, to all asked
    /// for it, in the order of `RequestReason`, the weakest first - to its users alone if its
    /// thread is `quiet` after a cancel: what was said still reaches everyone, so that every
    /// transcript keeps up with the history, but no agent is asked to answer it. Each notice and
    /// request is recorded, in the system's name, to whom it goes, before it is stamped and
    /// delivered: the history keeps it as it entered, to be stamped again as it is read from there.
    /// Whom none of it goes back to is `route_event_impl`'s to see to.
    async fn deliveries(
        &self,
        event: &Envelope,
        routing: Routing,
        position: Option<Position>,
        quiet: bool,
    ) -> Vec<(ActorId, Envelope)> {
        let Routing { audience, ask, agent_hops, notices } = routing;
        let deliver_to = match audience {
            Audience::Everybody => {
                // Of what happens in a thread, one that takes in its threads is delivered what
                // happens in its own (issue 557), as its actor tells (`Actor::takes`).
                let (recipients, happened_in) = (event.recipients(), event.thread());
                self.actors
                    .snapshot()
                    .iter()
                    .filter(|(id, channel_actor)| {
                        let takes = channel_actor.actor.takes();
                        recipients.goes_to(**id, takes, &channel_actor.threads.load(), happened_in)
                    })
                    .map(|(id, _)| *id)
                    .collect()
            }
            Audience::Only(only) => only,
        };
        let mut delivered = event.clone();
        delivered.context.position = position;
        self.stamp(&mut delivered);
        // Each as it reads the history, of the sender's context if it is one of its readers: what
        // it is given of an envelope is the same however it takes in the channel.
        let readers = self.context_readers_of(event).await;
        let sender = event.context.sender_id;
        let given = |id: ActorId| {
            let contexts = match sender {
                ActorId::Agent(agent) if readers.contains(&id) => BTreeSet::from([agent]),
                _ => BTreeSet::new(),
            };
            let reader = Reader::Participant { actor: id, contexts, takes: Takes::Channel };
            reader.given(&delivered, sender).map(|envelope| (id, envelope))
        };
        let mut deliveries: Vec<(ActorId, Envelope)> =
            deliver_to.into_iter().filter_map(given).collect();
        for (recipients, notice) in notices {
            let mut told = event.forward(notice.into());
            told.context.sender_id = ActorId::System;
            told.context.sender_name = ActorId::System.fixed_name().unwrap_or_default().to_string();
            told.context.position =
                self.append_history(&told, Audience::Only(recipients.clone())).await;
            self.stamp(&mut told);
            deliveries.extend(recipients.into_iter().map(|id| (id, told.clone())));
        }
        // A quiet thread asks only its users (issue 649): a request sets an agent running after
        // the cancel, while a user's starts nothing.
        let (ask, not_asked): (Vec<_>, Vec<_>) =
            ask.into_iter().partition(|(id, _)| !quiet || matches!(id, ActorId::User(_)));
        if !not_asked.is_empty() {
            debug!("Asking no agent for a response: the thread is quiet after a cancel");
        }
        let mut asked_for: BTreeMap<RequestReason, Vec<ActorId>> = BTreeMap::new();
        for (id, reason) in ask {
            asked_for.entry(reason).or_default().push(id);
        }
        for (reason, asked) in asked_for {
            let mut request = event.forward(ActorEvent::ResponseRequested { reason });
            request.context.agent_hops = agent_hops;
            request.context.position =
                match Recorded::of(&request, ActorId::System, Audience::Only(asked.clone())) {
                    Some(recorded) => self.record(recorded).await,
                    None => None,
                };
            self.stamp(&mut request);
            deliveries.extend(asked.into_iter().map(|id| (id, request.clone())));
        }
        deliveries
    }

    /// Records `envelope` in the channel's history, if it is something the
    /// history records (`ActorEvent::as_recorded`), sent by its sender to
    /// `audience` (issue 417): what is said as it arrives, a turn's steps
    /// too - nothing said is unsaid (issue 258) -, where a step of a plan
    /// begins before the step's messages (issue 263), a turn's end after
    /// them, a command an agent carried out (issue 269) and what came of
    /// what it did of its own accord (issue 284) before its turn's end, and
    /// a change of a message, admitted, so that it applies (`admit`, issues 234, 304).
    /// Stored at once; what others hear of a message in the line, or of one
    /// mentioning a user in another thread, as everybody may see it, is
    /// announced as news once it is stored (issues 404, 557): what a frontend
    /// shows of the channel. Returns the
    /// position of its entry, which what is delivered of it carries; `None`
    /// if nothing was recorded.
    async fn append_history(&self, envelope: &Envelope, audience: Audience) -> Option<Position> {
        self.record(Recorded::of(envelope, envelope.context.sender_id, audience)?).await
    }

    /// Records `recorded` in the channel's history by its state (`ChannelStateController::record`,
    /// `append_history`), and has the delegates of the delegations it moved on follow them (issues
    /// 557, 591, 598). Returns its position, or `None` if it was not recorded - a change of a
    /// message that changes nothing.
    async fn record(&self, recorded: Recorded) -> Option<Position> {
        let (position, moved) = self.state.record(recorded).await?;
        for (thread, delegation) in &moved {
            self.sync_delegate(*thread, delegation);
        }
        Some(position)
    }

    /// Follows the channel refusing `event`, if a delegate gave something with it (issue 557,
    /// `ChannelStateController::follow_refused`): stored, and its delegate in step with it - ahead
    /// of the rejection it is told.
    async fn follow_refused(&self, event: &Envelope) {
        if let Some((thread, delegation)) = self.state.follow_refused(event).await {
            self.sync_delegate(thread, &delegation);
        }
    }
}

/// What an actor is delivered of the channel's history where its inbox fell short (issue 223): read
/// as the actor, so that it is given what went to it, as it went to it - a user with what only
/// their owner sees of the agents whose context it may read now (`contexts_read_by`, issues 630,
/// 651), asked of those that sent something of what it reads alone, so that reading on from its
/// own join asks nothing; without what it sent itself, as `route_event_impl` delivers nothing back
/// to its sender but what the channel announced in its name; a command asked of the actor admitted
/// again, with the issuer's rights as they are now (issue 516), a turn's end with its answer,
/// stamped as what is delivered live.
#[async_trait]
impl Behind for ChannelLoop {
    async fn recorded_for(
        &self,
        actor: ActorId,
        takes: Takes,
        from: Position,
    ) -> Result<(Vec<Envelope>, Position)> {
        let end = self.state.read(|state| state.history().end()).await;
        let to = from.after(CAPACITY as u64).min(end);
        if from >= to {
            return Ok((Vec::new(), from));
        }
        let reader = match actor {
            ActorId::User(_) => {
                let range = self.history_store.entries(self.id, &Reader::Channel, from..to).await?;
                let senders = range.iter().filter_map(|node| match node.entry.sender {
                    ActorId::Agent(agent) => Some(agent),
                    _ => None,
                });
                let contexts = self.contexts_read_by(actor, senders.collect()).await;
                Reader::Participant { actor, contexts, takes }
            }
            _ => Reader::participant(actor, takes),
        };
        let mut delivered = Vec::new();
        for node in self.history_store.entries(self.id, &reader, from..to).await? {
            let mut envelope = node.entry.delivered_at(node.seq);
            if envelope.context.sender_id == actor && envelope.event.sent_by() != SentBy::Channel {
                continue;
            }
            // A command asked of this agent is admitted again, with the
            // issuer's rights as they are now (issue 516): whoever lost a
            // role meanwhile has no command carried out that the role allowed.
            if let ActorEvent::CommandRequested { agent, command, args } = &envelope.event {
                if *agent == actor {
                    let issuer = self.admitted_in(&envelope);
                    let context = &envelope.context;
                    if self.admit_command(&issuer, context, actor, command, args).await.is_err() {
                        debug!("Left out {}: not admitted again", envelope.describe());
                        continue;
                    }
                }
            }
            if let ActorEvent::TurnFinished { messages, .. } = &mut envelope.event {
                *messages = self.history_store.answer(self.id, &reader, node.seq).await?;
            }
            self.stamp(&mut envelope);
            delivered.push(envelope);
        }
        Ok((delivered, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::actor::user::ChannelWatch;
    use crate::session::actor::Shown;
    use crate::session::channel::tests::*;
    use crate::session::channel::{
        require_opening, ChannelError, ChannelLoopChange, Ending, ResolvedParticipant, Thread,
        ThreadSpec,
    };
    use crate::session::moderator::broadcast_policy::BroadcastPolicy;
    use crate::session::moderator::{Moderator, Notice, ResponderPolicy, Routing};
    use crate::testing::Script;
    use crate::testing::StandIn;
    use anyhow::Result;
    use caelumora_api::actor::{Actor, Answering};
    use caelumora_api::component::ComponentImpl;
    use caelumora_api::transport::{EventReceiver, EventSender};
    use caelumora_domain::actor::{
        ActorEvent, ActorId, ActorState, Envelope, EventContext, Rejection, RequestReason,
        RetryTarget, SpanId,
    };
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::ApprovalStatus;
    use caelumora_domain::channel::{
        Brief, BriefStage, ChannelId, ChannelState, Circle, Delegation, Opening, Outcome, ThreadId,
        ThreadOrigin, Word,
    };
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::history::Recipients;
    use caelumora_domain::inquiry::Answer;
    use caelumora_domain::lock::Key;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId, MessageRole};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult};
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::User;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_domain::work::TurnId;
    use caelumora_locks::testing::TestLocks;
    use caelumora_security::SecurityContext;
    use caelumora_security::{AccessPolicy, AllowAllPolicy, Policies};
    use caelumora_store::testing::{record_users, stored_agent};
    use caelumora_store::{EntityStores, Persistence};
    use chrono::Utc;
    use std::collections::VecDeque;
    use std::fmt;
    use std::future;
    use std::iter;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::time;

    impl ChannelLoop {
        /// `event` let in as the channel admits it, asking nothing (`admitted_unchecked`).
        async fn let_in(&self, event: Envelope, running: &RunningActors) {
            let has_turns = running.has_turns(event.context.sender_id);
            self.enter(self.admitted_unchecked(event, has_turns).await, running).await;
        }
    }

    /// An actor that hands the test its inbox as it starts, and runs until it is aborted: what the
    /// channel delivers to it is read from there, as it is delivered.
    struct Handing {
        id: ActorId,
        takes: Takes,
        inbox: Mutex<Option<oneshot::Sender<Box<dyn EventReceiver>>>>,
    }

    impl fmt::Debug for Handing {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Handing").field("id", &self.id).finish_non_exhaustive()
        }
    }

    #[async_trait::async_trait]
    impl Actor for Handing {
        fn id(&self) -> ActorId {
            self.id
        }
        fn name(&self) -> Name {
            Name::new("handing").expect("a name")
        }
        fn event_filter(&self) -> fn(&Envelope) -> bool {
            |_| true
        }
        fn takes(&self) -> Takes {
            self.takes
        }
        async fn run(&self, rx: Box<dyn EventReceiver>, _tx: Box<dyn EventSender>) -> Result<()> {
            if let Some(inbox) = self.inbox.lock().unwrap().take() {
                let _ = inbox.send(rx);
            }
            future::pending().await
        }
        fn stop(&self) {}
        fn end(&self) {}
    }

    /// The tasks of `channel`'s actors as `run` holds them, none started yet; what the actors a
    /// test starts there send goes nowhere.
    fn none_running(channel: &ChannelLoop) -> RunningActors {
        let (event_tx, _) = mpsc::channel(1);
        channel.running_actors(event_tx)
    }

    /// The inbox of an actor of `id` that takes in the channel as `takes` says, started among
    /// `running`, opened at the history's start, which it reads on from up to `end`: what the
    /// channel delivers to it, read as it is delivered (`Handing`).
    async fn handing_from(
        running: &mut RunningActors,
        id: ActorId,
        takes: Takes,
        end: Position,
    ) -> Box<dyn EventReceiver> {
        let (inbox, handed) = oneshot::channel();
        let actor = Arc::new(Handing { id, takes, inbox: Mutex::new(Some(inbox)) });
        running.start(actor, Heard::default(), end);
        handed.await.expect("its inbox, as it starts")
    }

    /// The inbox of an actor of `id` that takes in the channel as `takes` says, started among
    /// `running` at the history's start: what the channel delivers to it from then on.
    async fn handing(
        running: &mut RunningActors,
        id: ActorId,
        takes: Takes,
    ) -> Box<dyn EventReceiver> {
        handing_from(running, id, takes, Position::START).await
    }

    /// Routes `event` in `channel` to `running` as the channel does once it
    /// recorded it: what is published of it decided by the moderator of its thread, then
    /// delivered.
    async fn routed(channel: &ChannelLoop, running: &RunningActors, event: Envelope) {
        let thread = channel.thread(event.context.thread_id).expect("its thread");
        let has_turns = running.has_turns(event.context.sender_id);
        let admitted = channel.admitted_unchecked(event, has_turns).await;
        let routing = thread.route(&admitted).await.unwrap_or_default();
        channel.route_event(running, admitted.into_envelope(), routing, None).await;
    }

    #[tokio::test]
    async fn a_users_own_message_is_shown_with_its_mentions_resolved() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let channel = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;
        let actor = channel.user_actor(alice.id).unwrap();
        let mut following = actor.watch();
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });

        actor
            .send_message(None, Some("@bob, look".to_string()), None, Vec::new())
            .await
            .expect("sent");

        let shown = time::timeout(Duration::from_secs(5), following.recv())
            .await
            .expect("shown by its actor, as it forwards it to the channel")
            .unwrap();
        running.abort();
        let ActorEvent::CompleteMessageGenerated(message) = shown.event else {
            panic!("its message, got {}", shown.event.kind())
        };
        assert_eq!(
            message.mentions,
            vec![ActorId::User(bob.id)],
            "as the channel resolves them (issue 220)"
        );
    }

    /// Sends every event back to its sender, once as it is and once as a
    /// `ChainCutOff` of its own, in the name of the system.
    #[derive(Debug)]
    struct TellsTheSender;

    #[async_trait::async_trait]
    impl Moderator for TellsTheSender {
        async fn route(&self, admitted: &Admitted) -> Routing {
            let sender = admitted.envelope().context.sender_id;
            let notice = Notice::ChainCutOff {
                message: MessageId::new(),
                max_agent_hops: 0,
                not_asked: Vec::new(),
            };
            Routing {
                audience: Audience::Only(vec![sender]),
                notices: vec![(vec![sender], notice)],
                ..Routing::default()
            }
        }
        fn add_actor(&self, _: Arc<dyn Actor>) {}
        fn remove_actor(&self, _: ActorId) {}
    }

    #[tokio::test]
    async fn the_sender_gets_back_only_what_the_moderator_sends_in_another_name() {
        let alice = make_user("alice");
        let bob = ActorId::Agent(AgentId::new());
        let channel = channel_moderated_by(&[&alice], Arc::new(TellsTheSender)).await;
        let mut actors = none_running(&channel);
        let mut rx = handing(&mut actors, bob, Takes::Threads).await;
        let said = Envelope::new(
            EventContext { sender_id: bob, ..channel.event_context() },
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![make_message(MessageId::new())],
                deferred: false,
            },
        );

        routed(&channel, &actors, said).await;
        let mut kinds = Vec::new();
        while let Some(envelope) = rx.try_recv().await {
            kinds.push(envelope.event.kind());
        }
        assert_eq!(
            kinds,
            ["ChainCutOff"],
            "its own message is not sent back, but what the system tells it is (issue 200)"
        );
    }

    /// Grants reading an agent's context (`READ_CONTEXT`) to its readers alone, and only as the
    /// channel asks it on its own, on the system's word (issue 651) - everything else to
    /// everybody: who of a channel's users may read whose context.
    #[derive(Debug)]
    struct ReadingContexts(Vec<ActorId>);

    #[async_trait]
    impl AccessPolicy for ReadingContexts {
        async fn check(&self, context: &SecurityContext, action: ActionType<'_>) -> bool {
            match action {
                ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == READ_CONTEXT => {
                    context.initiator_id == ActorId::System && self.0.contains(&context.caller_id)
                }
                _ => true,
            }
        }
    }

    /// A channel of `users` and of an agent of the first of them, whose context `readers` may read:
    /// the channel and the agent's id, by which it sends.
    async fn channel_with_an_agent(
        users: &[&User],
        readers: &[&User],
    ) -> (Arc<ChannelLoop>, ActorId) {
        let readers = readers.iter().map(|reader| ActorId::User(reader.id)).collect();
        let policies = Policies::by_default_rules(Arc::new(ReadingContexts(readers)));
        let store = Persistence::in_memory(policies);
        let stores = EntityStores::open(&store).unwrap();
        let participants = record_users(&stores, users).await;
        let owner = ActorId::User(users[0].id);
        let agent = stored_agent(&stores, "helper", make_personality("helper"), owner).await;
        let channel = channel_of(store, participants).await;
        (channel, ActorId::Agent(agent.id))
    }

    /// Issues 628, 651: whoever may read the sender's context is given a piece of its message
    /// streaming with its reasoning that is the owner's, in place of the piece as published, which
    /// everybody else is given.
    #[tokio::test]
    async fn whoever_may_read_the_senders_context_is_given_its_piece_in_place_of_the_published() {
        use caelumora_domain::confidentiality::Visibility;
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let (channel, helper) = channel_with_an_agent(&[&alice, &bob], &[&alice]).await;
        let mut running = none_running(&channel);
        let mut her_inbox = handing(&mut running, ActorId::User(alice.id), Takes::Channel).await;
        let mut his_inbox = handing(&mut running, ActorId::User(bob.id), Takes::Channel).await;
        let piece = Message {
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            ..make_message(MessageId::new())
        };
        let streaming = Envelope::new(
            EventContext { sender_id: helper, ..channel.event_context() },
            ActorEvent::PartialMessageGenerated(piece),
        );

        channel.route_event_impl(&running, &streaming, Routing::default(), None).await;
        let given = |envelope: Option<Envelope>| match envelope.map(|envelope| envelope.event) {
            Some(ActorEvent::PartialMessageGenerated(m)) => (m.content, m.reasoning),
            other => panic!("a piece, not {other:?}"),
        };
        let words = Some("hello".to_string());
        assert_eq!(
            given(her_inbox.try_recv().await),
            (words.clone(), Some("weighing".to_string()))
        );
        assert_eq!(given(his_inbox.try_recv().await), (words, None), "bob, as published");
        assert!(her_inbox.try_recv().await.is_none(), "once, in its place");
    }

    /// Issue 651: each recipient is given live what it sees of a message, as from the history - a
    /// person who invoked a call of it and may read its sender's context both their call whole
    /// and the owner's reasoning, a reader of the context what only the owner sees, the reasoning
    /// and the call as well, anybody else what is published.
    #[tokio::test]
    async fn each_is_given_live_all_it_sees_of_a_message() {
        use caelumora_domain::confidentiality::Visibility;
        use caelumora_domain::operation::{CallVisibility, Invoker};
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        let (channel, helper) =
            channel_with_an_agent(&[&alice, &bob, &carol], &[&alice, &bob]).await;
        let mut running = none_running(&channel);
        let mut inboxes = Vec::new();
        for user in [&alice, &bob, &carol] {
            inboxes.push(handing(&mut running, ActorId::User(user.id), Takes::Channel).await);
        }
        let message = Message {
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![ToolCall {
                visibility: CallVisibility::HIDDEN,
                invoker: Invoker::Person(alice.id),
                ..make_tool_call("recall")
            }],
            ..make_message(MessageId::new())
        };
        let said = Envelope::new(
            EventContext { sender_id: helper, ..channel.event_context() },
            ActorEvent::CompleteMessageGenerated(message),
        );

        channel.route_event_impl(&running, &said, Routing::default(), None).await;
        let mut given = Vec::new();
        for inbox in &mut inboxes {
            given.push(match inbox.try_recv().await.map(|envelope| envelope.event) {
                Some(ActorEvent::CompleteMessageGenerated(m)) => {
                    (m.reasoning.is_some(), m.tool_calls.len())
                }
                other => panic!("the message, not {other:?}"),
            });
        }
        assert_eq!(given, [(true, 1), (true, 1), (false, 0)], "alice, bob and carol");
    }

    /// Issue 651: a result only the owner sees, of a message of nothing else, is given live to
    /// whoever may read its sender's context, whole but for what its tool read, and to nobody
    /// else - the readers asked for it as for the owner's reasoning.
    #[tokio::test]
    async fn a_result_only_the_owner_sees_is_given_live_to_the_readers_of_the_context() {
        use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
        use caelumora_domain::operation::CallVisibility;
        use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let (channel, helper) = channel_with_an_agent(&[&alice, &bob], &[&alice]).await;
        let mut running = none_running(&channel);
        let mut her_inbox = handing(&mut running, ActorId::User(alice.id), Takes::Channel).await;
        let mut his_inbox = handing(&mut running, ActorId::User(bob.id), Takes::Channel).await;
        let call = ToolCall { visibility: CallVisibility::HIDDEN, ..make_tool_call("recall") };
        let read = KnowledgeRef {
            channel: channel.id,
            session: channel.session_id,
            source: KnowledgeSource::History { digest: None, from: None },
            classification: None,
            private: true,
        };
        let teal = || "teal".to_string();
        let recalled = ToolCallResult {
            knowledge: vec![read],
            ..ToolCallResult::of(&call, ToolResultStatus::Ok, teal(), Classification::PUBLIC)
        };
        let results = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![recalled],
            turn_id: Some(TurnId::new()),
            ..make_message(MessageId::new())
        };
        let said = Envelope::new(
            EventContext { sender_id: helper, ..channel.event_context() },
            ActorEvent::CompleteMessageGenerated(results),
        );

        channel.route_event_impl(&running, &said, Routing::default(), None).await;
        let result = match her_inbox.try_recv().await.map(|envelope| envelope.event) {
            Some(ActorEvent::CompleteMessageGenerated(m)) => m.tool_results[0].clone(),
            other => panic!("the result, not {other:?}"),
        };
        assert_eq!(result.content, "teal", "alice reads the agent's context");
        assert!(result.knowledge.is_empty(), "not what its tool read");
        assert!(his_inbox.try_recv().await.is_none(), "bob is given nothing of it");
    }

    /// What an actor leaving says still counts as it would have: one with turns of its own sends
    /// the end of its turn at the limit of the chain, and the chain is cut off.
    #[tokio::test]
    async fn the_end_of_a_turn_of_an_actor_leaving_at_the_limit_of_a_chain_cuts_it_off() {
        use crate::session::moderator::policy_moderator::{
            PolicyModerator, DEFAULT_CONTEXT_MESSAGES,
        };
        let alice = make_user("alice");
        let responders = ComponentImpl {
            id: "responders".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(BroadcastPolicy) as Arc<dyn ResponderPolicy>,
        };
        let moderator = Arc::new(PolicyModerator::new(responders, 1, DEFAULT_CONTEXT_MESSAGES));
        let channel = channel_moderated_by(&[&alice], moderator).await;
        let going = ActorId::Agent(AgentId::new());
        let context = EventContext { sender_id: going, agent_hops: 1, ..channel.event_context() };
        let said = Message {
            sender_id: going,
            role: MessageRole::Assistant,
            content: Some("and you?".to_string()),
            ..make_message(MessageId::new())
        };
        let turn_id = TurnId::new();
        let finished = ActorEvent::TurnFinished { turn_id, messages: vec![said], deferred: false };

        let mut running = none_running(&channel);
        told_to_leave(&mut running, going, SecurityContext::default(), Vec::new()).await;
        channel.handle_actor_event(Envelope::new(context, finished), &running).await;

        let entries = channel.history_entries().await;
        assert!(
            entries.iter().any(|entry| matches!(entry.event, ActorEvent::ChainCutOff { .. })),
            "its end of the turn is one hop further, past the limit: {entries:?}"
        );
    }

    #[tokio::test]
    async fn a_user_following_the_channel_is_told_when_a_chain_is_cut_off() {
        use crate::session::moderator::policy_moderator::{
            PolicyModerator, DEFAULT_CONTEXT_MESSAGES,
        };
        let alice = make_user("alice");
        let responders = ComponentImpl {
            id: "responders".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(BroadcastPolicy) as Arc<dyn ResponderPolicy>,
        };
        let moderator = Arc::new(PolicyModerator::new(responders, 1, DEFAULT_CONTEXT_MESSAGES));
        let channel =
            channel_moderated_by(&[&alice], Arc::<PolicyModerator>::clone(&moderator)).await;
        // One hop into a chain between agents, as the answer to a request.
        let talker = ActorId::Agent(AgentId::new());
        let context = EventContext { sender_id: talker, agent_hops: 1, ..channel.event_context() };
        let said = Message {
            sender_id: talker,
            role: MessageRole::Assistant,
            content: Some("and you?".to_string()),
            ..make_message(MessageId::new())
        };
        let answer = Envelope::new(
            context,
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![said],
                deferred: false,
            },
        );
        channel
            .adopt(
                Forger::with_turns(talker, vec![answer]),
                ResolvedParticipant::approver(channel.session_id, channel.id),
                in_thread_alone(ThreadId::line(channel.id)),
                None,
                None,
            )
            .await;
        let mut following = channel.user_actor(alice.id).unwrap().watch();
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });

        let told = time::timeout(Duration::from_secs(5), async {
            loop {
                if let ActorEvent::ChainCutOff { max_agent_hops, .. } =
                    following.recv().await.expect("the channel runs").event
                {
                    break max_agent_hops;
                }
            }
        })
        .await
        .expect("the web UI follows the user's actor, which is told (issues 200, 220)");
        assert_eq!(told, 1);
        running.abort();
    }

    /// The context the channel admits an envelope in is its sender's as the
    /// channel knows it (issue 516): a user's own; an agent's with its
    /// owner's rights, for whoever asked; one without rights for whoever
    /// takes no part. Never what the sender says of itself: an envelope
    /// carries none.
    #[tokio::test]
    async fn an_envelope_is_admitted_in_the_context_the_channel_builds_for_its_sender() {
        let (channel, _, agent, alice) = scripted_channel(Script::Hangs).await;
        let (her, its) = (ActorId::User(alice), ActorId::Agent(agent));
        let hers = channel.security_context_of(her, her);
        assert_eq!(
            (hers.caller_id, hers.owner_id, hers.principal_id, hers.initiator_id),
            (her, her, her, her),
            "her own"
        );
        let its_own = channel.security_context_of(its, her);
        assert_eq!(
            (its_own.caller_id, its_own.owner_id, its_own.principal_id, its_own.initiator_id),
            (its, her, her, her),
            "the agent's, with its owner's rights, on her word"
        );
        let stranger = ActorId::User(UserId::new());
        let nobody = channel.security_context_of(stranger, stranger);
        assert_eq!(nobody.caller_id, ActorId::None, "takes no part: no rights");
    }

    /// A command asked of an agent is admitted again as the agent reads it
    /// back from the history (issue 516): one it may not be asked for any
    /// more - here, one it does not carry out - is left out, and what else
    /// went to it is delivered.
    #[tokio::test]
    async fn a_command_read_back_from_the_history_is_admitted_again_for_its_agent() {
        let (channel, _, agent, alice) = scripted_channel(Script::Hangs).await;
        let (her, its) = (ActorId::User(alice), ActorId::Agent(agent));
        let from_her = |event| {
            Envelope::new(EventContext { sender_id: her, ..channel.event_context() }, event)
        };
        let command = ActorEvent::CommandRequested {
            command: "mark".to_string(),
            args: String::new(),
            agent: its,
        };
        let said = ActorEvent::CompleteMessageGenerated(Message {
            sender_id: her,
            ..make_message(MessageId::new())
        });
        let running = none_running(&channel);
        channel.let_in(from_her(command), &running).await;
        channel.let_in(from_her(said), &running).await;

        let (delivered, _) =
            channel.recorded_for(its, Takes::Threads, Position::START).await.unwrap();
        let kinds: Vec<_> = delivered.iter().map(|envelope| envelope.event.kind()).collect();
        assert!(
            kinds.contains(&"CompleteMessageGenerated") && !kinds.contains(&"CommandRequested"),
            "the message delivered, the command it does not carry out left out: {kinds:?}"
        );
    }

    /// Issue 643: an inbox reads on from the history as its actor takes in the channel, told as
    /// its task started: an actor with an agent's id that watches the whole channel is given what
    /// was said in another thread, one that hears its threads is not.
    #[tokio::test]
    async fn an_inbox_reads_on_from_the_history_as_its_actor_takes_in_the_channel() {
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::channel::{Participant, ThreadOrigin};
        use caelumora_security::Policies;
        use caelumora_store::testing::{record_users, stored_agent};
        use caelumora_store::{EntityStores, Persistence};
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let alice = make_user("alice");
        let mut participants = record_users(&stores, &[&alice]).await;
        let her = ActorId::User(alice.id);
        let agent = stored_agent(&stores, "helper", make_personality("plain"), her).await.id;
        participants.push(Participant::Agent(agent));
        let channel = channel_of(store, participants).await;
        let origin = ThreadOrigin { thread: ThreadId::line(channel.id), message: MessageId::new() };
        let system = SecurityContext::system();
        let elsewhere = channel
            .open_thread_by_procedure(&system, ThreadSpec::new(origin))
            .await
            .expect("opened");
        carry_out_requests(&channel, &mut none_running(&channel)).await;
        let said = Envelope::new(
            EventContext { sender_id: her, thread_id: elsewhere, ..channel.event_context() },
            ActorEvent::CompleteMessageGenerated(Message {
                sender_id: her,
                ..make_message(MessageId::new())
            }),
        );
        channel.let_in(said, &none_running(&channel)).await;
        let end = channel.state.read(|state| state.history().end()).await;

        let replayed = async |takes| {
            let mut running = none_running(&channel);
            let mut inbox = handing_from(&mut running, ActorId::Agent(agent), takes, end).await;
            let mut said_elsewhere = false;
            while let Some(envelope) = inbox.try_recv().await {
                said_elsewhere |= matches!(envelope.event, ActorEvent::CompleteMessageGenerated(_))
                    && envelope.context.thread_id == elsewhere;
            }
            said_elsewhere
        };
        assert!(replayed(Takes::Channel).await, "watching the whole channel, what was said there");
        assert!(!replayed(Takes::Threads).await, "hearing its threads, nothing of another");
    }

    /// Issues 630, 651: a user's inbox that reads on from the history is given an agent's message
    /// with what only its owner sees - its reasoning and its hidden call - where the user may read
    /// the agent's context now, also one of which nothing is published; a user who may not, and
    /// the agent's own inbox, which is given nothing of what it sent, are given nothing of it -
    /// asked on the system's word, as the channel decides on its own what an inbox is delivered.
    #[tokio::test]
    async fn an_inbox_reading_on_is_given_what_only_the_owner_sees_by_its_rights() {
        use caelumora_domain::confidentiality::Visibility;
        use caelumora_domain::operation::CallVisibility;
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let (channel, its) = channel_with_an_agent(&[&alice, &bob], &[&alice]).await;
        let her = ActorId::User(alice.id);
        let hidden = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            visibility: CallVisibility::HIDDEN,
            ..make_tool_call("recall")
        };
        let thinking = Message {
            sender_id: its,
            role: MessageRole::Assistant,
            content: None,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![hidden],
            ..make_message(MessageId::new())
        };
        let from_it = Envelope::new(
            EventContext { sender_id: its, ..channel.event_context() },
            ActorEvent::CompleteMessageGenerated(thinking.clone()),
        );
        channel.let_in(from_it, &none_running(&channel)).await;

        let said_by_it = |delivered: Vec<Envelope>| -> Vec<Message> {
            delivered
                .into_iter()
                .filter_map(|envelope| match envelope.event {
                    ActorEvent::CompleteMessageGenerated(m) if m.id == thinking.id => Some(m),
                    _ => None,
                })
                .collect()
        };
        let (delivered, _) =
            channel.recorded_for(her, Takes::Channel, Position::START).await.unwrap();
        let given: Vec<_> = said_by_it(delivered)
            .iter()
            .map(|m| (m.reasoning.clone(), m.reasoning_visibility, m.tool_calls.len()))
            .collect();
        assert_eq!(
            given,
            [(Some("weighing".to_string()), Visibility::Owner, 1)],
            "alice, who may read its context: its reasoning, marked as hers, and the call"
        );
        let readers = [
            (ActorId::User(bob.id), Takes::Channel, "bob, who may not"),
            (its, Takes::Threads, "the agent"),
        ];
        for (reader, takes, who) in readers {
            let (delivered, _) =
                channel.recorded_for(reader, takes, Position::START).await.unwrap();
            assert!(said_by_it(delivered).is_empty(), "nothing of it for {who}");
        }
    }

    #[tokio::test]
    async fn a_record_of_old_is_read_back_by_all_but_its_sender() {
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::channel::Participant;
        use caelumora_security::{OwnershipPolicy, Policies};
        use caelumora_store::testing::{record_users, stored_agent};
        use caelumora_store::{EntityStores, Persistence};
        let store =
            Persistence::in_memory(Policies::by_default_rules(Arc::new(OwnershipPolicy::new())));
        let stores = EntityStores::open(&store).unwrap();
        let alice = make_user("alice");
        let mut participants = record_users(&stores, &[&alice]).await;
        let her = ActorId::User(alice.id);
        let agent = stored_agent(&stores, "helper", make_personality("plain"), her).await.id;
        participants.push(Participant::Agent(agent));
        let channel = channel_of(store, participants).await;
        let its = ActorId::Agent(agent);
        // What an agent once told the channel of a command it carried out in its turn (issue 645):
        // nobody sends it any more, so it is only read back from the history - by every reader of
        // the channel but its sender, which the channel's own word would be given back.
        let told = ActorEvent::CommandExecuted {
            command: "compact".to_string(),
            args: String::new(),
            output: "done".to_string(),
            to: None,
            turn_id: Some(TurnId::new()),
        };
        assert_eq!(told.sent_by(), SentBy::Nobody);
        let from_it =
            Envelope::new(EventContext { sender_id: its, ..channel.event_context() }, told);
        channel.let_in(from_it, &none_running(&channel)).await;

        let told_of = |delivered: Vec<Envelope>| {
            delivered
                .iter()
                .filter(|envelope| matches!(envelope.event, ActorEvent::CommandExecuted { .. }))
                .count()
        };
        let (delivered, _) =
            channel.recorded_for(her, Takes::Channel, Position::START).await.unwrap();
        assert_eq!(told_of(delivered), 1, "she reads it back");
        let (delivered, _) =
            channel.recorded_for(its, Takes::Channel, Position::START).await.unwrap();
        assert_eq!(told_of(delivered), 0, "its sender is not given it back");
    }

    #[tokio::test]
    async fn an_actor_cannot_speak_in_the_name_of_another() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let talker = ActorId::Agent(AgentId::new());
        let her = ActorId::User(alice.id);
        let said = |sender: ActorId, author: ActorId, text: &str| {
            let message = Message {
                sender_id: author,
                role: MessageRole::Assistant,
                content: Some(text.to_string()),
                ..make_message(MessageId::new())
            };
            Envelope::new(
                EventContext { sender_id: sender, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(message),
            )
        };
        let envelopes = vec![
            said(her, talker, "as alice's envelope"),
            said(talker, her, "as alice's message"),
            // On alice's behalf - she asked - but said by itself: as an agent answers.
            Envelope {
                context: EventContext {
                    sender_id: talker,
                    initiator_id: her,
                    ..channel.event_context()
                },
                ..said(talker, talker, "its own")
            },
        ];
        channel
            .adopt(
                Forger::sending(talker, envelopes),
                ResolvedParticipant::approver(channel.session_id, channel.id),
                in_thread_alone(ThreadId::line(channel.id)),
                None,
                None,
            )
            .await;
        let mut events = channel.observe();
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });

        let entered = time::timeout(Duration::from_secs(5), async {
            loop {
                if let ActorEvent::CompleteMessageGenerated(message) =
                    events.recv().await.expect("the channel runs").event
                {
                    break message.content.into_iter().collect::<Vec<_>>();
                }
            }
        })
        .await
        .expect("what it said in its own name enters");
        assert_eq!(entered, ["its own"], "nothing it said in another's name entered before it");
        let history: Vec<_> =
            channel.history().await.iter().filter_map(|m| m.content.clone()).collect();
        assert_eq!(history, ["its own"], "nor the history");
        running.abort();
    }

    #[tokio::test]
    async fn who_joined_or_left_is_the_channel_s_word_alone() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let her = ActorId::User(alice.id);
        let stranger = ActorId::User(UserId::new());
        let from_her = |event| {
            Envelope::new(EventContext { sender_id: her, ..channel.event_context() }, event)
        };
        let mut actors = none_running(&channel);
        let mut hers = handing(&mut actors, her, Takes::Channel).await;

        // In her own name, but no actor's to say (issue 408).
        channel
            .process_envelope(
                from_her(ActorEvent::ParticipantJoined {
                    participant: stranger,
                    name: "mallory".to_string(),
                    into_channel: false,
                }),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from_her(ActorEvent::ParticipantLeft {
                    participant: her,
                    name: "alice".to_string(),
                    until: Position::new(0),
                    out_of_channel: false,
                }),
                &actors,
            )
            .await;
        // Nor a thread opened, closed (issue 557) or delegated (issue 621).
        let line = ThreadId::line(channel.id);
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let thread = ThreadId::new();
        channel
            .process_envelope(from_her(ActorEvent::ThreadOpened { thread, origin }), &actors)
            .await;
        channel
            .process_envelope(from_her(ActorEvent::ThreadClosed { thread: line }), &actors)
            .await;
        let recipient_name = "her".to_string();
        let delegated = ActorEvent::ThreadDelegated { thread, recipient: her, recipient_name };
        channel.process_envelope(from_her(delegated), &actors).await;

        let recorded: Vec<_> =
            channel.history_entries().await.into_iter().map(|entry| entry.event).collect();
        assert!(
            matches!(
                recorded.as_slice(),
                [
                    ActorEvent::ParticipantJoined { .. },
                    ActorEvent::EventRejected { .. },
                    ActorEvent::EventRejected { .. },
                    ActorEvent::EventRejected { .. },
                    ActorEvent::EventRejected { .. },
                    ActorEvent::EventRejected { .. }
                ]
            ),
            "after her own join, nothing of it is recorded, only that it was not let in (issue 417): \
             {recorded:?}"
        );
        let to_her_alone = channel
            .reading_history(|history| {
                history.entries().skip(1).all(|node| {
                    node.entry.sender == ActorId::System
                        && node.entry.recipients == Recipients::only(vec![her])
                })
            })
            .await;
        assert!(to_her_alone, "told to her alone, in the system's name");
        let mut rejected = Vec::new();
        while let Some(envelope) = hers.try_recv().await {
            if let ActorEvent::EventRejected { rejected: kind, reason, .. } = envelope.event {
                rejected.push((kind, reason));
            }
        }
        assert_eq!(
            rejected,
            [
                ("ParticipantJoined".to_string(), Rejection::Invalid),
                ("ParticipantLeft".to_string(), Rejection::Invalid),
                ("ThreadOpened".to_string(), Rejection::Invalid),
                ("ThreadClosed".to_string(), Rejection::Invalid),
                ("ThreadDelegated".to_string(), Rejection::Invalid)
            ],
            "and she is told so"
        );
    }

    /// Issues 419, 567: a person's answer to an approval says their own part alone - who decided is
    /// the approver's to say -, so one that says someone else's is not let in, before anything is
    /// asked of it; nor is a decision from anyone but an approver.
    #[tokio::test]
    async fn an_answer_to_an_approval_says_its_senders_part_alone() {
        use caelumora_domain::approval::{ApprovalDecision, ApprovalVerdict};
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let (her, bob) = (ActorId::User(alice.id), ActorId::User(UserId::new()));
        let from_her = |event| {
            Envelope::new(EventContext { sender_id: her, ..channel.event_context() }, event)
        };
        let mut actors = none_running(&channel);
        let mut hers = handing(&mut actors, her, Takes::Channel).await;
        let part = |by: ActorId| ApprovalDecision {
            by,
            name: String::new(),
            by_rule: None,
            at: Utc::now(),
        };
        let answered = |decision| ActorEvent::InquiryAnswered {
            id: Default::default(),
            answer: Answer::Approval { approved: true, decision },
        };
        // A decision is the approver's alone.
        let decided = ActorEvent::InquiryDecided {
            verdict: ApprovalVerdict {
                decisions: vec![part(her)],
                ..ApprovalVerdict::new(Default::default(), AgentId::new())
            },
            status: ApprovalStatus::Approved,
        };
        for event in [answered(part(bob)), decided] {
            channel.process_envelope(from_her(event), &actors).await;
        }

        let mut rejected = Vec::new();
        while let Some(envelope) = hers.try_recv().await {
            if let ActorEvent::EventRejected { rejected: kind, reason, .. } = envelope.event {
                rejected.push((kind, reason));
            }
        }
        assert_eq!(
            rejected,
            [
                ("InquiryAnswered".to_string(), Rejection::Invalid),
                ("InquiryDecided".to_string(), Rejection::Invalid)
            ],
            "someone else's answer, or a decision of hers: not let in"
        );
    }

    /// Issues 567, 649: an answer to an inquiry comes from a user; what an actor did not take goes
    /// to someone else taking part - not back to itself, nor to someone who takes no part.
    #[tokio::test]
    async fn an_answer_comes_from_a_user_and_a_refusal_goes_to_someone_else_taking_part() {
        use caelumora_domain::approval::ApprovalDecision;
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let her = ActorId::User(alice.id);
        let (agent, stranger) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        let mut actors = none_running(&channel);
        let mut hers = handing(&mut actors, her, Takes::Channel).await;
        let mut agents = handing(&mut actors, agent, Takes::Threads).await;
        let sent = |sender: ActorId, event: ActorEvent| {
            Envelope::new(EventContext { sender_id: sender, ..channel.event_context() }, event)
        };
        let refused = |to| ActorEvent::EventRefused {
            to,
            refused: "MessageModified".to_string(),
            message: None,
            reason: Rejection::Invalid,
        };
        let decision =
            ApprovalDecision { by: agent, name: String::new(), by_rule: None, at: Utc::now() };
        let approved = ActorEvent::InquiryAnswered {
            id: Default::default(),
            answer: Answer::Approval { approved: true, decision },
        };
        let ActorId::Agent(agent_id) = agent else { unreachable!("an agent") };
        // Questions are put to persons alone, and answered by them (issue 649).
        let declined = ActorEvent::InquiryAnswered {
            id: Default::default(),
            answer: Answer::Declined { agent_id },
        };

        channel.process_envelope(sent(agent, approved), &actors).await;
        channel.process_envelope(sent(agent, declined), &actors).await;
        for to in [agent, stranger] {
            channel.process_envelope(sent(agent, refused(to)), &actors).await;
        }
        channel.process_envelope(sent(agent, refused(her)), &actors).await;

        let mut rejected = Vec::new();
        while let Some(envelope) = agents.try_recv().await {
            if let ActorEvent::EventRejected { rejected: kind, reason, .. } = envelope.event {
                rejected.push((kind, reason));
            }
        }
        assert_eq!(
            rejected,
            [
                ("InquiryAnswered".to_string(), Rejection::Invalid),
                ("InquiryAnswered".to_string(), Rejection::Invalid),
                ("EventRefused".to_string(), Rejection::Invalid),
                ("EventRefused".to_string(), Rejection::Invalid)
            ],
            "an agent's answers, to an approval and to questions, a refusal to itself or to a \
             stranger: not let in"
        );
        let mut told = Vec::new();
        while let Some(envelope) = hers.try_recv().await {
            told.push(envelope.event.kind());
        }
        assert_eq!(told, ["EventRefused"], "a refusal to her, let in and delivered to her");
    }

    #[tokio::test]
    async fn the_channel_wakes_only_whom_the_moderator_asks_to_respond() {
        let alice = make_user("alice");
        let context = SecurityContext::new(ActorId::User(alice.id));
        let (asked, other) = (sleeper(), sleeper());
        let channel =
            channel_moderated_by(&[&alice], Arc::new(AskBack::mentioned(asked.id()))).await;
        for actor in [&asked, &other] {
            // Who it is does not matter to routing: the channel only looks it up.
            channel
                .adopt(
                    Arc::<StandIn>::clone(actor),
                    ResolvedParticipant::approver(channel.session_id, channel.id),
                    in_thread_alone(ThreadId::line(channel.id)),
                    None,
                    None,
                )
                .await;
        }
        let said = || {
            Envelope::new(
                EventContext { sender_id: ActorId::User(alice.id), ..channel.event_context() },
                ActorEvent::TurnFinished {
                    turn_id: TurnId::new(),
                    messages: vec![make_message(MessageId::new())],
                    deferred: false,
                },
            )
        };

        routed(&channel, &none_running(&channel), said()).await;
        assert!(asked.woken(), "asked to respond, it is woken to do so");
        assert!(!other.woken(), "not addressed, it sleeps on");

        // A quiet channel asks no agent, and wakes nobody.
        asked.sleep();
        channel.cancel(&context, None).await.expect("permitted");
        routed(&channel, &none_running(&channel), said()).await;
        assert!(!asked.woken(), "no agent is asked in a quiet channel");
    }

    #[tokio::test]
    async fn a_channel_admits_only_what_may_flow_into_it_in_its_senders_name() {
        use caelumora_security::OwnershipPolicy;
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(OwnershipPolicy::new())).await;
        let alice_id = ActorId::User(alice.id);
        let from = |sender: ActorId, classification: Classification| {
            Envelope::new(
                EventContext { sender_id: sender, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    classification,
                    ..make_message(MessageId::new())
                }),
            )
        };
        let internal = Classification::general(Confidentiality::Internal);
        let actors = none_running(&channel);
        channel.process_envelope(from(alice_id, internal.clone()), &actors).await;
        channel
            .process_envelope(
                from(alice_id, Classification::general(Confidentiality::Confidential)),
                &actors,
            )
            .await;
        assert_eq!(channel.history().await.len(), 1, "not above the channel");

        // A tool result is a part of its own.
        let call = ToolCall { id: None, arguments: serde_json::json!({}), ..make_tool_call("f") };
        let result = ToolCallResult::of(
            &call,
            Default::default(),
            "secret".to_string(),
            Classification::general(Confidentiality::Confidential),
        );
        let mut with_result = from(alice_id, internal);
        if let ActorEvent::CompleteMessageGenerated(message) = &mut with_result.event {
            message.tool_results.push(result);
        }
        channel.process_envelope(with_result, &actors).await;
        assert_eq!(channel.history().await.len(), 1, "nor with a result above the channel");
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn a_change_to_a_message_enters_the_channel_only_from_its_author_as_it_stands() {
        use caelumora_security::OwnershipPolicy;
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(OwnershipPolicy::new())).await;
        let (alice_id, bob_id) = (ActorId::User(alice.id), ActorId::User(UserId::new()));
        let from = |sender: ActorId, event| {
            Envelope::new(EventContext { sender_id: sender, ..channel.event_context() }, event)
        };
        let said = Message {
            sender_id: alice_id,
            content: Some("helo".to_string()),
            ..make_message(MessageId::new())
        };
        let modified = |sender: ActorId, content: &str| Message {
            sender_id: sender,
            content: Some(content.to_string()),
            timestamp: Utc::now(),
            ..said.clone()
        };
        let revoked = || ActorEvent::MessageRevoked { message: said.id, at: Utc::now() };
        let actors = none_running(&channel);
        channel
            .process_envelope(
                from(alice_id, ActorEvent::CompleteMessageGenerated(said.clone())),
                &actors,
            )
            .await;
        let entries = || async { channel.reading_history(|history| history.entries().len()).await };

        channel
            .process_envelope(
                from(bob_id, ActorEvent::MessageModified(modified(bob_id, "bob's"))),
                &actors,
            )
            .await;
        channel.process_envelope(from(bob_id, revoked()), &actors).await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::MessageModified(Message {
                        id: MessageId::new(),
                        ..modified(alice_id, "nothing said")
                    }),
                ),
                &actors,
            )
            .await;
        assert_eq!(
            entries().await,
            2,
            "her join and what she said: neither a change by another nor of what was never said"
        );

        channel
            .process_envelope(
                from(alice_id, ActorEvent::MessageModified(modified(alice_id, "hello"))),
                &actors,
            )
            .await;
        let standing = channel.message(said.id).await.expect("said");
        assert_eq!(
            (standing.content.as_deref(), standing.modified.is_some()),
            (Some("hello"), true),
            "its author modifies it"
        );

        // Reclassified as the policy says (issue 239): here, with nobody
        // owning the channel, by its author alone.
        let reclassified =
            |classification| ActorEvent::MessageReclassified { message: said.id, classification };
        let above = Classification::general(Confidentiality::Confidential);
        channel.process_envelope(from(bob_id, reclassified(Classification::PUBLIC)), &actors).await;
        channel.process_envelope(from(alice_id, reclassified(above)), &actors).await;
        assert_eq!(entries().await, 3, "neither by another nor above the channel");
        channel
            .process_envelope(from(alice_id, reclassified(Classification::PUBLIC)), &actors)
            .await;
        assert_eq!(
            channel.message(said.id).await.map(|m| m.classification),
            Some(Classification::PUBLIC),
            "its author releases it"
        );

        channel.process_envelope(from(alice_id, revoked()), &actors).await;
        assert!(
            channel
                .message(said.id)
                .await
                .is_some_and(|m| m.revoked.is_some() && m.content.is_none()),
            "and takes it back"
        );
        channel.process_envelope(from(alice_id, revoked()), &actors).await;
        channel
            .process_envelope(
                from(alice_id, ActorEvent::MessageModified(modified(alice_id, "again"))),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(alice_id, reclassified(Classification::CHANNEL_DEFAULT)),
                &actors,
            )
            .await;
        assert_eq!(entries().await, 5, "nothing changes it once taken back");
        assert_eq!(channel.history().await.len(), 1, "it stays in its place");

        // Only an agent is asked to answer again, and only for its own message.
        let mut routed = channel.observe();
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Message(said.id),
                        author: alice_id,
                    },
                ),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Message(said.id),
                        author: ActorId::Agent(AgentId::new()),
                    },
                ),
                &actors,
            )
            .await;
        // An answer under way only of an agent of the channel.
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Turn(TurnId::new()),
                        author: alice_id,
                    },
                ),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Turn(TurnId::new()),
                        author: ActorId::Agent(AgentId::new()),
                    },
                ),
                &actors,
            )
            .await;
        // A nudge only of someone else in the channel (issue 278).
        channel
            .process_envelope(
                from(alice_id, ActorEvent::NudgeRequested { participant: alice_id }),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::NudgeRequested { participant: ActorId::Agent(AgentId::new()) },
                ),
                &actors,
            )
            .await;
        assert!(routed.try_recv().is_err(), "neither a user's message nor one another said, nor a turn of someone who is no agent here, nor a nudge of oneself or of a stranger");
    }

    #[tokio::test]
    async fn the_channel_keeps_the_end_of_its_history_and_reads_the_rest_from_the_store() {
        use caelumora_domain::history::WINDOW;
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let alice_id = ActorId::User(alice.id);
        let from = |event| {
            Envelope::new(EventContext { sender_id: alice_id, ..channel.event_context() }, event)
        };
        let said = |n: usize| Message {
            sender_id: alice_id,
            content: Some(format!("message {n}")),
            ..make_message(MessageId::new())
        };
        let mut actors = none_running(&channel);
        let _alices = handing(&mut actors, alice_id, Takes::Channel).await;
        let first = said(0);
        channel
            .process_envelope(from(ActorEvent::CompleteMessageGenerated(first.clone())), &actors)
            .await;
        for n in 1..250 {
            channel
                .process_envelope(from(ActorEvent::CompleteMessageGenerated(said(n))), &actors)
                .await;
        }
        let (base, end, digest) = channel
            .reading_history(|history| (history.base(), history.end(), history.digest()))
            .await;
        assert_eq!(
            (base, end),
            (end.before(WINDOW), Position::new(251)),
            "the channel holds the end of its history (issue 379), after her join"
        );
        assert_eq!(
            channel.visible_messages(alice_id, Takes::Channel).await.len(),
            250,
            "the store all of it"
        );

        // A message before the window is changed as any: the check reads the store.
        channel
            .process_envelope(
                from(ActorEvent::MessageModified(Message {
                    content: Some("changed".to_string()),
                    ..first.clone()
                })),
                &actors,
            )
            .await;
        assert_eq!(
            channel.message(first.id).await.and_then(|m| m.content).as_deref(),
            Some("changed")
        );

        let states = channel.runtime.kernel().state_store();
        let loaded = states.get::<ChannelState>(channel.id).await.unwrap().unwrap();
        assert!(loaded.history().base() > Position::START, "loaded from where its window began");
        assert_ne!(loaded.history().digest(), digest, "with the change after it");
        assert_eq!(loaded.history().end(), Position::new(252));
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn a_user_changes_only_their_own_message_and_learns_why_not() {
        use caelumora_security::OwnershipPolicy;
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let channel = channel_with(&[&alice, &bob], Arc::new(OwnershipPolicy::new())).await;
        let (alice_id, bob_id) = (ActorId::User(alice.id), ActorId::User(bob.id));
        let said = Message {
            sender_id: alice_id,
            content: Some("helo".to_string()),
            ..make_message(MessageId::new())
        };
        let from = |sender: ActorId, event| {
            Envelope::new(EventContext { sender_id: sender, ..channel.event_context() }, event)
        };
        let mut actors = none_running(&channel);
        let mut alices = handing(&mut actors, alice_id, Takes::Channel).await;
        let mut bobs = handing(&mut actors, bob_id, Takes::Channel).await;
        let rejected = async |rx: &mut Box<dyn EventReceiver>| {
            let mut rejections = Vec::new();
            while let Some(envelope) = rx.try_recv().await {
                if let ActorEvent::EventRejected { rejected, message, reason } = envelope.event {
                    assert_eq!(
                        envelope.context.sender_id,
                        ActorId::System,
                        "in the channel's name"
                    );
                    rejections.push((rejected, message, reason));
                }
            }
            rejections
        };
        channel
            .process_envelope(
                from(alice_id, ActorEvent::CompleteMessageGenerated(said.clone())),
                &actors,
            )
            .await;

        // What the channel does not let in, it tells its sender alone, and
        // why (issue 304).
        let above = Classification::general(Confidentiality::Confidential);
        let modified = |content: &str, classification: &Classification| {
            ActorEvent::MessageModified(Message {
                content: Some(content.to_string()),
                classification: classification.clone(),
                ..said.clone()
            })
        };
        let reclassified = |classification: &Classification| ActorEvent::MessageReclassified {
            message: said.id,
            classification: classification.clone(),
        };
        let revoked = |message| ActorEvent::MessageRevoked { message, at: Utc::now() };
        channel
            .process_envelope(
                from(bob_id, modified("bob's", &Classification::CHANNEL_DEFAULT)),
                &actors,
            )
            .await;
        channel.process_envelope(from(bob_id, revoked(said.id)), &actors).await;
        channel
            .process_envelope(from(bob_id, reclassified(&Classification::PUBLIC)), &actors)
            .await;
        let kind = |rejected: &str, reason| (rejected.to_string(), Some(said.id), reason);
        assert_eq!(
            rejected(&mut bobs).await,
            [
                kind("MessageModified", Rejection::Forbidden),
                kind("MessageRevoked", Rejection::Forbidden),
                kind("MessageReclassified", Rejection::Forbidden)
            ],
            "not his"
        );
        let never = MessageId::new();
        channel.process_envelope(from(alice_id, revoked(never)), &actors).await;
        channel.process_envelope(from(alice_id, modified("hello", &above)), &actors).await;
        channel.process_envelope(from(alice_id, reclassified(&above)), &actors).await;
        let secret = Message { classification: above.clone(), ..make_message(MessageId::new()) };
        channel
            .process_envelope(
                from(alice_id, ActorEvent::CompleteMessageGenerated(secret.clone())),
                &actors,
            )
            .await;
        assert_eq!(
            rejected(&mut alices).await,
            [
                ("MessageRevoked".to_string(), Some(never), Rejection::MessageNotFound),
                kind("MessageModified", Rejection::ClassificationRefused),
                kind("MessageReclassified", Rejection::ClassificationRefused),
                (
                    "CompleteMessageGenerated".to_string(),
                    Some(secret.id),
                    Rejection::ClassificationRefused
                ),
            ],
            "never said, and never above the channel - the flow, not her permission"
        );
        assert!(rejected(&mut bobs).await.is_empty(), "nor is anyone else told");
        channel.process_envelope(from(alice_id, revoked(said.id)), &actors).await;
        channel
            .process_envelope(
                from(alice_id, modified("hello", &Classification::CHANNEL_DEFAULT)),
                &actors,
            )
            .await;
        for event in [
            revoked(said.id),
            reclassified(&Classification::PUBLIC),
            ActorEvent::RetryRequested { target: RetryTarget::Message(said.id), author: alice_id },
        ] {
            channel.process_envelope(from(alice_id, event), &actors).await;
        }
        assert_eq!(
            rejected(&mut alices).await,
            [
                kind("MessageModified", Rejection::MessageUnchangeable),
                kind("MessageRevoked", Rejection::MessageUnchangeable),
                kind("MessageReclassified", Rejection::MessageUnchangeable),
                kind("RetryRequested", Rejection::MessageUnchangeable),
            ],
            "taken back, it stays so - the door's to tell, not her actor's (issue 567)"
        );

        // A request to answer again names an agent taking part, of a
        // message as of a turn (issue 362): of one that left, its sender is
        // told, rather than it being dropped unseen.
        let gone = ActorId::Agent(AgentId::new());
        let its = Message {
            sender_id: gone,
            role: MessageRole::Assistant,
            content: Some("said before it left".to_string()),
            ..make_message(MessageId::new())
        };
        channel
            .process_envelope(
                from(gone, ActorEvent::CompleteMessageGenerated(its.clone())),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Message(its.id),
                        author: gone,
                    },
                ),
                &actors,
            )
            .await;
        channel
            .process_envelope(
                from(
                    alice_id,
                    ActorEvent::RetryRequested {
                        target: RetryTarget::Turn(TurnId::new()),
                        author: gone,
                    },
                ),
                &actors,
            )
            .await;
        assert_eq!(
            rejected(&mut alices).await,
            [
                ("RetryRequested".to_string(), Some(its.id), Rejection::Invalid),
                ("RetryRequested".to_string(), None, Rejection::Invalid),
            ],
            "an agent that left answers nothing again"
        );

        // Her actor reads only what it needs to make a modification or to address a request to
        // answer again - a message not there it cannot -, and leaves whether it may or can be done
        // to the channel, as above (issue 567): a message taken back is sent all the same.
        let hers = channel.user_actor(alice.id).unwrap();
        let his = channel.user_actor(bob.id).unwrap();
        let error = |result: Result<SpanId>| {
            result.expect_err("refused").downcast::<ChannelError>().expect("a channel's error")
        };
        assert!(
            matches!(
                error(hers.modify_message(MessageId::new(), None, None, Vec::new()).await),
                ChannelError::MessageNotFound { .. }
            ),
            "nothing to modify"
        );
        assert!(
            matches!(
                error(his.request_retry(MessageId::new()).await),
                ChannelError::MessageNotFound { .. }
            ),
            "nobody to ask"
        );
        hers.modify_message(said.id, Some("hello".to_string()), None, Vec::new())
            .await
            .expect("taken back, for the channel to reject");
        hers.revoke_message(MessageId::new()).await.expect("never said, for the channel to reject");
        hers.reclassify_message(said.id, Classification::PUBLIC)
            .await
            .expect("taken back, for the channel to reject");
        his.request_retry(said.id).await.expect("taken back, for the channel to reject");
    }

    #[tokio::test]
    async fn a_removal_is_announced_in_the_channel_in_the_name_of_who_removed_after_the_farewell() {
        let Stuck { channel, context, agent, helper, mut events, running } =
            stuck_in_a_turn().await;

        channel.remove_participant(&context, ActorId::Agent(agent)).await.expect("permitted");

        // What a frontend needs to end the turn it shows: who is gone -
        // announced once the actor's task has ended, after the end of its
        // turn, which it tells itself (issue 262); nothing of it follows.
        let (removed, farewell_first) = time::timeout(Duration::from_secs(5), async {
            let mut farewell = false;
            loop {
                let envelope = events.recv().await.expect("the channel is running");
                if envelope.context.sender_id == ActorId::Agent(agent)
                    && matches!(envelope.event, ActorEvent::TurnGivenUp { .. })
                {
                    farewell = true;
                }
                if let ActorEvent::ParticipantLeft { participant, .. } = envelope.event {
                    break (
                        (envelope.context.sender_id, envelope.context.sender_name, participant),
                        farewell,
                    );
                }
            }
        })
        .await
        .expect("the removal is announced");
        assert_eq!(removed, (context.caller_id, "alice".to_string(), ActorId::Agent(agent)));
        assert!(farewell_first, "the agent's farewell precedes the announcement");
        settled(&helper, ActorState::Idle).await;
        time::sleep(Duration::from_millis(50)).await;
        while let Ok(envelope) = events.try_recv() {
            assert_ne!(
                envelope.context.sender_id,
                ActorId::Agent(agent),
                "nothing of it follows the announcement: {}",
                envelope.describe()
            );
        }
        running.abort();
    }

    #[tokio::test]
    async fn nothing_of_a_removed_participant_enters_the_channel_once_its_task_has_ended() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let mut events = channel.observe();
        let gone = ActorId::Agent(AgentId::new());
        let late = Envelope::new(
            EventContext::new(channel.session_id, channel.id, gone, "helper".to_string()),
            ActorEvent::TurnGivenUp {
                turn_id: TurnId::new(),
                reason: GivenUpReason::Failed { message: "too late".to_string() },
            },
        );

        // Its actor no longer runs, nor is it leaving: it was aborted.
        channel.handle_actor_event(late, &none_running(&channel)).await;

        assert!(events.try_recv().is_err(), "what a removed participant sends is dropped");
    }

    /// Issue 593: waiting for the actors of a channel to end is answered once every one of them
    /// that runs has ended - as `run` sees its task end -, and at once where none runs.
    #[tokio::test]
    async fn ending_the_actors_is_answered_once_the_last_has_ended() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        carry_out_requests(&channel, &mut running).await;
        let hers = ActorId::User(alice.id);
        assert!(running.runs(hers), "her actor runs");

        let ended = tokio::spawn(channel.request(ChannelLoopChange::End).carried_out());
        carry_out_requests(&channel, &mut running).await;
        time::sleep(Duration::from_millis(20)).await;
        assert!(!ended.is_finished(), "not while it runs");
        channel.actor(hers).expect("hers").stop();
        let task = time::timeout(Duration::from_secs(1), running.next_ended()).await;
        let task = task.expect("told to stop, her task ends");
        assert_eq!(task.id, hers, "hers");
        assert!(!ended.is_finished(), "not before `run` has taken its end in");
        channel.task_ended(task, &running).await;
        assert!(ended.await.unwrap(), "once it has");

        let ended = tokio::spawn(channel.request(ChannelLoopChange::End).carried_out());
        carry_out_requests(&channel, &mut running).await;
        assert!(ended.await.unwrap(), "at once where none runs");
    }

    /// Issue 104: the actors of a channel that never ran - taken out of its session before it
    /// started - are told to leave all the same, so that whoever follows one learns it ended.
    #[tokio::test]
    async fn the_actors_of_a_channel_that_never_ran_are_told_to_leave() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let outboxes = channel.runtime.kernel().outbox_manager();
        let mut following = ChannelWatch::of(&outboxes.outbox(channel.id, ActorId::User(alice.id)));
        channel.end_actors(Ending::Leave).await;
        channel.never_to_run();
        let shown = time::timeout(Duration::from_secs(1), following.next()).await;
        assert!(matches!(shown, Ok(Ok(Shown::Ended))), "her actor ended");
    }

    /// Issue 593: what an actor sends as its channel is deleted - the turn it gives up - is in the
    /// channel by the time ending its actors returns, before the channel is stopped.
    #[tokio::test]
    async fn what_actors_send_as_they_end_is_in_the_channel_once_they_have_ended() {
        let Stuck { channel, agent, mut events, running, .. } = stuck_in_a_turn().await;
        channel.end_actors(Ending::Leave).await;
        running.abort();
        let given_up = iter::from_fn(|| events.try_recv().ok()).any(|envelope| {
            envelope.context.sender_id == ActorId::Agent(agent)
                && matches!(envelope.event, ActorEvent::TurnGivenUp { .. })
        });
        assert!(given_up, "the turn it gave up entered the channel");
    }

    /// Starts an actor of `id` with turns of its own among `running` and tells it to leave on
    /// behalf of `remover`, its end not taken in: its inbox closed, `carried_out` answered once its
    /// leave is announced.
    async fn told_to_leave(
        running: &mut RunningActors,
        id: ActorId,
        remover: SecurityContext,
        carried_out: Vec<oneshot::Sender<()>>,
    ) {
        let with_turns = StandIn::new(id, "helper", ActorState::Idle);
        running.start(Arc::new(with_turns), Heard::default(), Position::START);
        let name = "helper".to_string();
        let leaving = Leaving { remover, name, until: Position::START, carried_out };
        assert!(running.leave(id, leaving).is_none(), "it runs");
    }

    /// Carries out what `channel` was handed so far, as `run` does with what it receives, and
    /// gives the receiver back.
    async fn carry_out_requests(channel: &ChannelLoop, running: &mut RunningActors) {
        let taken = channel.requests_rx.lock().unwrap().take();
        let mut requests = taken.expect("not taken by `run`");
        while let Ok(request) = requests.try_recv() {
            channel.apply_change(request, running).await;
        }
        *channel.requests_rx.lock().unwrap() = Some(requests);
    }

    /// Issue 602: one outside a thread whose circle is closed says nothing there - the door's rule
    /// (`Rejection::ClosedCircle`, asked ahead of a person's message too, issue 690): what they
    /// say is not let in, and draws in nobody, neither them nor whom they mention; the same said in
    /// a thread whose circle is open enters, and draws in both.
    #[tokio::test]
    async fn what_one_outside_a_closed_circle_says_is_not_let_in_and_draws_in_nobody() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let channel = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;
        let (hers, his) = (ActorId::User(alice.id), ActorId::User(bob.id));
        let system = SecurityContext::system();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let line = ThreadId::line(channel.id);
        let opened = async |circle| {
            let thread = ThreadId::new();
            let origin = ThreadOrigin { thread: line, message: MessageId::new() };
            let opening = Opening { origin, by: system.caller_id, circle, owned: Vec::new() };
            let moderator = channel.moderator().await.unwrap();
            let moderated = Arc::new(Thread::new(moderator, Some(opening.clone())));
            let opening = ChannelLoopChange::Open(thread, opening, moderated, system.clone());
            drop(channel.request(opening));
            thread
        };
        let (open, closed) = (opened(Circle::Open).await, opened(Circle::Closed).await);
        carry_out_requests(&channel, &mut running).await;
        let said_in = |thread, text: &str| {
            let said = Message {
                sender_id: hers,
                content: Some(text.to_string()),
                ..make_message(MessageId::new())
            };
            let context =
                EventContext { sender_id: hers, thread_id: thread, ..channel.event_context() };
            Envelope::new(context, ActorEvent::CompleteMessageGenerated(said))
        };

        channel.process_envelope(said_in(open, "@bob, here"), &running).await;
        assert!(channel.runs_in(hers, open) && channel.runs_in(his, open), "both drawn in");
        channel.process_envelope(said_in(closed, "@bob, there"), &running).await;
        assert!(!channel.runs_in(hers, closed), "she is not drawn in");
        assert!(!channel.runs_in(his, closed), "nor whom she mentions");
        let said: Vec<_> = channel.history().await.into_iter().filter_map(|m| m.content).collect();
        assert_eq!(said, ["@bob, here"], "what she said in the closed circle is not let in");
    }

    /// Issue 602: nobody is taken into a closed circle - the circle's rule, beside the door's
    /// (`ChannelStateController::entering`): what one inside it says there enters, and whom it
    /// mentions is not drawn in.
    #[tokio::test]
    async fn whom_one_inside_a_closed_circle_mentions_is_not_drawn_in() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let channel = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;
        let his = ActorId::User(bob.id);
        let system = SecurityContext::system();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let closed = ThreadId::new();
        let origin = ThreadOrigin { thread: ThreadId::line(channel.id), message: MessageId::new() };
        let opening =
            Opening { origin, by: system.caller_id, circle: Circle::Closed, owned: Vec::new() };
        let moderator = channel.moderator().await.unwrap();
        let moderated = Arc::new(Thread::new(moderator, Some(opening.clone())));
        drop(channel.request(ChannelLoopChange::Open(closed, opening, moderated, system.clone())));
        carry_out_requests(&channel, &mut running).await;
        let inside = ActorId::Agent(AgentId::new());
        let participant = ResolvedParticipant::approver(channel.session_id, channel.id);
        let its = Arc::new(StandIn::without_turns(inside, "inside"));
        channel.adopt(its, participant, in_thread_alone(closed), None, None).await;
        let said = Message {
            sender_id: inside,
            content: Some("@bob, come".to_string()),
            ..make_message(MessageId::new())
        };
        let context =
            EventContext { sender_id: inside, thread_id: closed, ..channel.event_context() };
        let saying = Envelope::new(context, ActorEvent::CompleteMessageGenerated(said));

        channel.process_envelope(saying, &running).await;
        let said: Vec<_> = channel.history().await.into_iter().filter_map(|m| m.content).collect();
        assert_eq!(said, ["@bob, come"], "said inside, it enters");
        assert!(!channel.runs_in(his, closed), "whom it mentions is not drawn in");
    }

    /// Issue 593: `run` answers a leave of one without an actor, an opening, a brief - one it drops
    /// as not taken (issue 598) - and a closing at once.
    #[tokio::test]
    async fn run_answers_at_once_what_it_carries_out_at_once() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let system = SecurityContext::system();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let line = ThreadId::line(channel.id);
        let gone = ActorId::Agent(AgentId::new());
        let leave = ChannelLoopChange::Leave(gone, "gone".to_string(), system.clone());
        let left = channel.request(leave);
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let thread = ThreadId::new();
        let opening =
            Opening { origin, by: system.caller_id, circle: Circle::Closed, owned: Vec::new() };
        let moderator = channel.moderator().await.unwrap();
        let moderated = Arc::new(Thread::new(moderator, Some(opening.clone())));
        let opening = ChannelLoopChange::Open(thread, opening, moderated, system.clone());
        let opened = channel.request(opening);
        let briefs = VecDeque::new();
        let delegation = Delegation {
            giver: gone,
            recipient: gone,
            initiator: gone,
            briefs,
            word: Word::NotDue,
            briefed_in: None,
        };
        let delegating = ChannelLoopChange::Delegate(ThreadId::new(), delegation, system.clone());
        let delegated = channel.request(delegating);
        let mut running = channel.running_actors(event_tx);
        carry_out_requests(&channel, &mut running).await;
        assert!(left.carried_out().await, "a leave without an actor, announced at once");
        assert!(opened.carried_out().await, "an opening, announced");
        assert!(
            !delegated.carried_out().await,
            "a brief dropped for a thread the channel holds not: answered at once as not taken"
        );

        let close = channel.request(ChannelLoopChange::Close(thread, system.clone()));
        carry_out_requests(&channel, &mut running).await;
        assert!(close.carried_out().await, "a closing, announced");
    }

    /// Issue 659: the delegate `run` starts as a brief is delegated into a thread is taken in at
    /// once, as `run` changes who runs in the channel itself: a brief delegated behind it is handed
    /// to it, not to a second delegate, and a closing behind it lets it go before it would start.
    #[tokio::test]
    async fn a_delegate_run_starts_is_taken_in_at_once() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let system = SecurityContext::system();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let line = ThreadId::line(channel.id);
        let opened = async |thread: ThreadId| {
            let origin = ThreadOrigin { thread: line, message: MessageId::new() };
            let opening =
                Opening { origin, by: system.caller_id, circle: Circle::Closed, owned: Vec::new() };
            let moderator = channel.moderator().await.unwrap();
            let moderated = Arc::new(Thread::new(moderator, Some(opening.clone())));
            drop(channel.request(ChannelLoopChange::Open(
                thread,
                opening,
                moderated,
                system.clone(),
            )));
        };
        let giver = ActorId::User(alice.id);
        let recipient = ActorId::Agent(AgentId::new());
        let delegating = |thread: ThreadId| {
            let brief = Brief {
                message: make_message(MessageId::new()),
                calling_message: MessageId::new(),
                stage: BriefStage::Waiting,
            };
            let briefs = VecDeque::from([brief]);
            let delegation = Delegation {
                giver,
                recipient,
                initiator: giver,
                briefs,
                word: Word::NotDue,
                briefed_in: None,
            };
            channel.request(ChannelLoopChange::Delegate(thread, delegation, system.clone()))
        };

        // Its participants started, as it starts.
        carry_out_requests(&channel, &mut running).await;
        let participants = running.tasks();
        let thread = ThreadId::new();
        opened(thread).await;
        let first = delegating(thread);
        let second = delegating(thread);
        carry_out_requests(&channel, &mut running).await;
        assert!(first.carried_out().await && second.carried_out().await, "both briefs taken");
        let started = running.tasks() - participants;
        assert_eq!(started, 1, "one delegate started, the second brief handed to it");

        let closed = ThreadId::new();
        opened(closed).await;
        let delegated = delegating(closed);
        let closing = channel.request(ChannelLoopChange::Close(closed, system.clone()));
        carry_out_requests(&channel, &mut running).await;
        assert!(delegated.carried_out().await && closing.carried_out().await, "both answered");
        let delegate = ActorId::Delegate(closed);
        assert!(channel.actor(delegate).is_none(), "its delegate let go with the thread");
        assert!(!running.runs(delegate), "and never started");
        assert_eq!(running.tasks() - participants, 1, "only the first thread's delegate runs");
    }

    /// Issue 659: once it runs, `run` takes renames in - the handles built anew by the name
    /// announced, one of who takes no part changing nothing - and answers a removal of one who
    /// neither runs nor attends at once, letting nobody go.
    #[tokio::test]
    async fn run_takes_renames_in_and_answers_a_removal_of_nobody_at_once() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let system = SecurityContext::system();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let hers = ActorId::User(alice.id);
        let renamed = |id: ActorId, name: &str| {
            let renamed = Some((id, Name::new(name).unwrap()));
            channel.request(ChannelLoopChange::Mentions(renamed))
        };
        let as_alicia = renamed(hers, "Alicia");
        let nobodys = renamed(ActorId::User(UserId::new()), "Alice");
        let nobody = ActorId::Agent(AgentId::new());
        let removal = channel.request(ChannelLoopChange::Remove(nobody, system));
        carry_out_requests(&channel, &mut running).await;

        assert!(as_alicia.carried_out().await && nobodys.carried_out().await, "renames answered");
        assert!(removal.carried_out().await, "the removal answered");
        assert_eq!(channel.mentions().resolve("@alicia", &[]).0, [hers], "by the name announced");
        assert!(channel.mentions().resolve("@alice", &[]).0.is_empty(), "nobody else renamed");
        assert!(channel.actor(hers).is_some(), "the removal let nobody go");
    }

    /// Issue 602: a leave is announced in every thread the participant took part in - the first
    /// of them as the leave of the channel (issue 603).
    #[tokio::test]
    async fn a_leave_is_announced_in_every_thread_taken_part_in() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let mut events = channel.observe();
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let (line, thread) = (ThreadId::line(channel.id), ThreadId::new());
        let system = SecurityContext::system();
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let key = Key::Thread(channel.session_id, channel.id, thread);
        let held = TestLocks::default();
        let locks = held.holding(key);
        let spec = ThreadSpec::new(origin);
        let locked = locks.locked(key).unwrap();
        let _opened = channel.open_thread(&locked, &system, thread, &spec).await.expect("opened");
        carry_out_requests(&channel, &mut running).await;
        let gone = ActorId::Agent(AgentId::new());
        let announcing = Answering::in_channel(channel.session_id, channel.id, "system", &system)
            .in_thread(line);
        let in_both = BTreeSet::from([line, thread]);
        let joined = channel.state.join(gone, "gone".to_string(), &in_both, None, &announcing);
        assert!(joined.await.stored.is_ok(), "who leaves took part");
        let left = channel.request(ChannelLoopChange::Leave(gone, "gone".to_string(), system));
        carry_out_requests(&channel, &mut running).await;
        assert!(left.carried_out().await, "announced");

        let mut announced = BTreeSet::new();
        let mut of_channel = 0;
        while let Ok(event) = events.try_recv() {
            if let ActorEvent::ParticipantLeft { participant, out_of_channel, .. } = event.event {
                assert_eq!(participant, gone, "who left");
                announced.insert(event.context.thread_id);
                of_channel += usize::from(out_of_channel);
            }
        }
        assert_eq!(announced, BTreeSet::from([line, thread]), "in each");
        assert_eq!(of_channel, 1, "one of them the leave of the channel");
    }

    /// Issue 602: one whose membership of a thread was recorded while it was let go - after the
    /// channel took its actor out, before `run` took the leave in - leaves that thread as well:
    /// `run` announces the leave in every thread it has a membership in as it takes the leave in.
    #[tokio::test]
    async fn a_leave_is_announced_in_a_thread_drawn_into_while_letting_go() {
        let (channel, context, agent, _) = scripted_channel(Script::Answers("ok".into())).await;
        let helper = ActorId::Agent(agent);
        let thread = channel.opened_as_run_opens(&context).await;
        assert!(channel.runs(helper), "it runs");
        let mut events = channel.observe();
        channel.remove_actor(helper, &context).await;
        // Its membership of the thread recorded, as a procedure taking it in would record it.
        let announcing = Answering::in_channel(channel.session_id, channel.id, "system", &context)
            .in_thread(thread);
        let joined = channel.state.join_thread(helper, "helper".into(), thread, true, &announcing);
        assert!(joined.await.expect("drawn in").stored.is_ok());
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });

        time::timeout(Duration::from_secs(5), async {
            loop {
                let envelope = events.recv().await.expect("open");
                let left = matches!(
                    envelope.event,
                    ActorEvent::ParticipantLeft { participant, .. } if participant == helper
                );
                if left && envelope.context.thread_id == thread {
                    break;
                }
            }
        })
        .await
        .expect("its leave announced in the thread it was drawn into");
        running.abort();
    }

    /// Issue 593: `run` runs on, empty, until it is aborted; then it has run once, and a request
    /// handed in after is answered with nothing, at once.
    #[tokio::test]
    async fn run_runs_once_until_aborted_and_what_is_handed_in_after_is_answered_with_nothing() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });
        channel.end_actors(Ending::Stop).await;
        time::sleep(Duration::from_millis(50)).await;
        assert!(!running.is_finished(), "empty, it runs on");
        running.abort();
        assert!(running.await.is_err_and(|e| e.is_cancelled()), "until it is aborted");

        let gone = ActorId::Agent(AgentId::new());
        let late = channel.request(ChannelLoopChange::Leave(
            gone,
            "gone".to_string(),
            SecurityContext::system(),
        ));
        let answered = time::timeout(Duration::from_secs(1), late.carried_out()).await;
        assert!(!answered.expect("answered at once"), "with nothing");
        assert!(channel.run().await.is_err(), "it runs once");
    }

    /// Issue 593: a leave asked for again while the actor is leaving - one let go while it rests -
    /// is announced once and answered to both, once its task has ended.
    #[tokio::test]
    async fn a_leave_asked_again_while_leaving_is_answered_to_both_once_announced() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let system = SecurityContext::system();
        let line = ThreadId::line(channel.id);
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let helper = ActorId::Agent(AgentId::new());
        let in_line = BTreeSet::from([line]);
        let announcing = Answering::in_channel(channel.session_id, channel.id, "system", &system)
            .in_thread(line);
        let joined = channel.state.join(helper, "helper".to_string(), &in_line, None, &announcing);
        assert!(joined.await.stored.is_ok(), "who leaves took part");
        told_to_leave(&mut running, helper, system.clone(), Vec::new()).await;

        let leave = || ChannelLoopChange::Leave(helper, "helper".to_string(), system.clone());
        let left = tokio::spawn(channel.request(leave()).carried_out());
        let again = tokio::spawn(channel.request(leave()).carried_out());
        carry_out_requests(&channel, &mut running).await;
        time::sleep(Duration::from_millis(20)).await;
        assert!(!left.is_finished() && !again.is_finished(), "not while it is still leaving");

        let Some(mut left_actor) = running.take_left(helper) else { panic!("leaving") };
        let Some(leaving) = left_actor.leaving.take() else { panic!("leaving") };
        assert_eq!(leaving.carried_out.len(), 2, "both asked");
        channel.announce_removal(helper, leaving, &running).await;
        assert!(left.await.unwrap() && again.await.unwrap(), "both answered once announced");
        let entries = channel.history_entries().await;
        let left = entries.iter().filter(|e| matches!(e.event, ActorEvent::ParticipantLeft { .. }));
        assert_eq!(left.count(), 1, "announced once: {entries:?}");
    }

    #[tokio::test]
    async fn what_a_leaving_actor_sends_enters_the_channel_until_its_task_has_ended() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let mut events = channel.observe();
        let going = ActorId::Agent(AgentId::new());
        let turn_id = TurnId::new();
        let farewell = Envelope::new(
            EventContext::new(channel.session_id, channel.id, going, "helper".to_string()),
            ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left },
        );

        // Told to stop, its task still runs: what it says is its own (issue 262) - the end of its
        // turn, too, as it has turns of its own as it told as its task started.
        let mut running = none_running(&channel);
        told_to_leave(&mut running, going, SecurityContext::default(), Vec::new()).await;
        channel.handle_actor_event(farewell, &running).await;

        let heard = events.try_recv().expect("the farewell enters the channel");
        assert!(matches!(
            heard.event,
            ActorEvent::TurnGivenUp { turn_id: id, .. } if id == turn_id
        ));
        assert_eq!(heard.context.sender_id, going);
    }

    #[tokio::test]
    async fn a_removal_still_pending_is_announced_before_an_actor_starts_under_the_same_id() {
        let (channel, context, agent, _) = scripted_channel(Script::Hangs).await;
        let mut events = channel.observe();
        let participant = ActorId::Agent(agent);
        let joined = channel.actors.get(participant).expect("the agent takes part");

        // Its old actor's task has ended - `add_participant` waited for it -
        // but `run` has not seen that yet when the new actor's start comes.
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let (left, old_leave) = oneshot::channel();
        told_to_leave(&mut running, participant, context.clone(), vec![left]).await;
        let from = Some(Position::START);
        let by = Some(context.clone());
        let change = ChannelLoopChange::Start(joined, TakenIn::Already, from, by);
        let (carried_out, started) = oneshot::channel();
        channel.apply_change(Request { change, carried_out }, &mut running).await;
        assert!(old_leave.await.is_ok(), "the old actor's leave answered (issue 593)");
        assert!(started.await.is_ok(), "and the start");

        let announced = events.try_recv().expect("the removal is announced");
        assert!(
            matches!(
                announced.event,
                ActorEvent::ParticipantLeft { participant: p, .. } if p == participant
            ),
            "{}",
            announced.describe()
        );
        assert_eq!(announced.context.sender_id, context.caller_id, "in the remover's name");
        let shared = events.try_recv().expect("what it is given of the history is told after it");
        assert!(
            matches!(
                shared.event,
                ActorEvent::HistoryShared { participant: p, from: Position::START, by, .. }
                    if p == participant && by == context.caller_id
            ),
            "{}",
            shared.describe()
        );
        assert_eq!(
            shared.context.sender_id,
            ActorId::System,
            "in the system's name, for whom it names (issue 417)"
        );
        let added = events.try_recv().expect("the join is announced after it");
        assert!(
            matches!(
                added.event,
                ActorEvent::ParticipantJoined { participant: p, .. } if p == participant
            ),
            "{}",
            added.describe()
        );
        assert!(running.delivers_to(participant), "and then the new actor runs");
    }

    #[tokio::test]
    async fn a_newcomer_reads_what_it_was_given_then_its_join_then_what_is_said_from_there_on() {
        let alice = make_user("alice");
        let context = SecurityContext::new(ActorId::User(alice.id));
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let said = || {
            Envelope::new(
                EventContext { sender_id: ActorId::User(alice.id), ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: ActorId::User(alice.id),
                    ..make_message(MessageId::new())
                }),
            )
        };
        let (event_tx, _event_rx) = mpsc::channel(10);
        let mut running = channel.running_actors(event_tx);
        let start_all = async |running: &mut RunningActors| {
            carry_out_requests(&channel, running).await;
        };
        start_all(&mut running).await;
        let (newcomer, mut told) = Listener::new(ActorId::User(UserId::new()));
        let newcomer = Arc::new(newcomer.keeping(Heard::default()).watching());
        let from = channel.reading_history(|history| history.end()).await;

        // Taken in, but `run` has not started it yet: what is said meanwhile
        // has no inbox to go to.
        channel
            .adopt(
                Arc::<Listener>::clone(&newcomer),
                ResolvedParticipant::approver(channel.session_id, channel.id),
                in_thread_alone(ThreadId::line(channel.id)),
                Some(from),
                Some(context.clone()),
            )
            .await;
        channel.let_in(said(), &running).await;
        start_all(&mut running).await;
        channel.let_in(said(), &running).await;

        let mut heard = Vec::new();
        while heard.len() < 4 {
            let delivered = time::timeout(Duration::from_secs(5), told.delivered.recv())
                .await
                .expect("taken in")
                .expect("the listener runs");
            heard.push((delivered.event.kind(), delivered.context.position));
        }
        drop(running);
        assert_eq!(heard, [
            ("CompleteMessageGenerated", Some(from)),
            ("HistoryShared", Some(from.next())),
            ("ParticipantJoined", Some(from.after(2))),
            ("CompleteMessageGenerated", Some(from.after(3))),
        ], "what was said before it ran, read from the history, its join, and what is said from there on: nothing twice, nothing missed (issues 423, 223)");
    }

    #[tokio::test]
    async fn a_cancelled_channel_delivers_what_is_said_but_asks_no_agent_until_asked_to_wake() {
        let alice = make_user("alice");
        let context = SecurityContext::new(ActorId::User(alice.id));
        let bob = ActorId::Agent(AgentId::new());
        let channel = channel_moderated_by(&[&alice], Arc::new(AskBack::mentioned(bob))).await;
        let mut actors = none_running(&channel);
        let mut rx = handing(&mut actors, bob, Takes::Threads).await;
        let from_alice = |event| {
            Envelope::new(
                EventContext { sender_id: ActorId::User(alice.id), ..channel.event_context() },
                event,
            )
        };
        let said = || {
            from_alice(ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![make_message(MessageId::new())],
                deferred: false,
            })
        };
        let delivered = async |rx: &mut Box<dyn EventReceiver>| {
            let mut kinds = Vec::new();
            while let Some(envelope) = rx.try_recv().await {
                kinds.push(envelope.event.kind());
            }
            kinds
        };

        channel.cancel(&context, None).await.expect("permitted");
        routed(&channel, &actors, said()).await;
        assert_eq!(
            delivered(&mut rx).await,
            ["TurnFinished"],
            "what was said still arrives, but no agent is asked"
        );

        // A message alone does not wake it: its sender asks for that, as a
        // user's actor does with every message (issue 90).
        routed(&channel, &actors, from_alice(ActorEvent::WakeupRequested)).await;
        delivered(&mut rx).await; // this test's moderator forwards the request, too
        routed(&channel, &actors, said()).await;
        assert_eq!(
            delivered(&mut rx).await,
            ["TurnFinished", "ResponseRequested"],
            "woken, the channel asks again"
        );
    }

    #[tokio::test]
    async fn cancelling_one_actor_ends_its_turn_alone_and_keeps_the_channel_answering() {
        let alice = make_user("alice");
        let context = SecurityContext::new(ActorId::User(alice.id));
        let (cancelled, other) = (sleeper(), sleeper());
        let channel =
            channel_moderated_by(&[&alice], Arc::new(AskBack::mentioned(other.id()))).await;
        for actor in [&cancelled, &other] {
            channel
                .adopt(
                    Arc::<StandIn>::clone(actor),
                    ResolvedParticipant::approver(channel.session_id, channel.id),
                    in_thread_alone(ThreadId::line(channel.id)),
                    None,
                    None,
                )
                .await;
        }

        channel.cancel_actor(&context, cancelled.id()).await.expect("permitted");
        assert!(cancelled.cancelled(), "its turn is ended");
        assert!(!other.cancelled(), "the other's goes on");

        let said = Envelope::new(
            EventContext { sender_id: ActorId::User(alice.id), ..channel.event_context() },
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![make_message(MessageId::new())],
                deferred: false,
            },
        );
        routed(&channel, &none_running(&channel), said).await;
        assert!(other.woken(), "the channel is not quiet: the next message is answered");

        let stranger = ActorId::Agent(AgentId::new());
        let error = channel.cancel_actor(&context, stranger).await.expect_err("not in the channel");
        assert!(
            matches!(
                error.downcast_ref::<ChannelError>(),
                Some(ChannelError::NotAParticipant { .. })
            ),
            "{error}"
        );
        let error = channel.wakeup_actor(&context, stranger).await.expect_err("nor to be woken");
        assert!(
            matches!(
                error.downcast_ref::<ChannelError>(),
                Some(ChannelError::NotAParticipant { .. })
            ),
            "the same error: {error}"
        );
    }

    /// Issue 557: of what happens in a thread, an agent is delivered what happens in its own, a
    /// user what happens in any.
    #[tokio::test]
    async fn an_agent_is_delivered_what_happens_in_its_thread_and_a_user_what_happens_in_any() {
        let (channel, _, agent, alice) = scripted_channel(Script::Hangs).await;
        let (agent, alice) = (ActorId::Agent(agent), ActorId::User(alice));
        let said_in = |thread_id| {
            Envelope::new(
                EventContext { sender_id: alice, thread_id, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: alice,
                    ..make_message(MessageId::new())
                }),
            )
        };
        let in_line = said_in(ThreadId::line(channel.id));
        let in_line: Vec<ActorId> = channel
            .deliveries(&in_line, Routing::default(), None, false)
            .await
            .into_iter()
            .map(|(to, _)| to)
            .collect();
        assert!(in_line.contains(&agent), "an agent, what is said in its thread");
        let elsewhere = said_in(ThreadId::new());
        let elsewhere: Vec<ActorId> = channel
            .deliveries(&elsewhere, Routing::default(), None, false)
            .await
            .into_iter()
            .map(|(to, _)| to)
            .collect();
        assert!(!elsewhere.contains(&agent), "an agent, nothing of another thread");
        assert!(elsewhere.contains(&alice), "a user, what is said in any thread");
    }

    /// Issue 643: of what happens in a thread, an actor is delivered as it takes in the channel,
    /// not as its id says: one with an agent's id that watches the whole channel what happens in
    /// any thread, one that hears its threads nothing of another.
    #[tokio::test]
    async fn an_actor_is_delivered_as_it_takes_in_the_channel_not_by_its_kind() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let watching = ActorId::Agent(AgentId::new());
        let hearing = ActorId::Agent(AgentId::new());
        for actor in [
            StandIn::watching(watching, "watching"),
            StandIn::new(hearing, "hearing", ActorState::Idle),
        ] {
            // Who it is does not matter to delivery: the channel asks the actor.
            channel
                .adopt(
                    Arc::new(actor),
                    ResolvedParticipant::approver(channel.session_id, channel.id),
                    in_thread_alone(ThreadId::line(channel.id)),
                    None,
                    None,
                )
                .await;
        }
        let alice = ActorId::User(alice.id);
        let elsewhere = Envelope::new(
            EventContext {
                sender_id: alice,
                thread_id: ThreadId::new(),
                ..channel.event_context()
            },
            ActorEvent::CompleteMessageGenerated(Message {
                sender_id: alice,
                ..make_message(MessageId::new())
            }),
        );
        let delivered: Vec<ActorId> = channel
            .deliveries(&elsewhere, Routing::default(), None, false)
            .await
            .into_iter()
            .map(|(to, _)| to)
            .collect();
        assert!(delivered.contains(&watching), "one watching, what is said in any thread");
        assert!(!delivered.contains(&hearing), "one hearing its threads, nothing of another");
    }

    /// Issue 557: what enters the channel is routed in the thread it happens in - its line - and
    /// recorded there; what names a thread the channel does not have is not let in, and its
    /// sender is told why, in the thread it named.
    #[tokio::test]
    async fn an_event_enters_in_its_thread_and_one_of_no_thread_of_the_channel_is_not_let_in() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let alice_id = ActorId::User(alice.id);
        let said = |thread_id: ThreadId, text: &str| {
            Envelope::new(
                EventContext { sender_id: alice_id, thread_id, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: alice_id,
                    content: Some(text.to_string()),
                    ..make_message(MessageId::new())
                }),
            )
        };
        let mut actors = none_running(&channel);
        let mut alices = handing(&mut actors, alice_id, Takes::Channel).await;
        let (line, elsewhere) = (ThreadId::line(channel.id), ThreadId::new());
        channel.process_envelope(said(line, "in the line"), &actors).await;
        channel.process_envelope(said(elsewhere, "elsewhere"), &actors).await;

        let mut rejections = Vec::new();
        while let Some(envelope) = alices.try_recv().await {
            if let ActorEvent::EventRejected { reason, .. } = envelope.event {
                rejections.push((reason, envelope.context.thread_id));
            }
        }
        assert_eq!(rejections, [(Rejection::Invalid, elsewhere)], "told why, in the thread named");
        let recorded = channel
            .reading_history(|history| {
                history
                    .entries()
                    .filter_map(|node| match node.entry.event() {
                        ActorEvent::CompleteMessageGenerated(message) => {
                            Some((message.content.clone(), node.entry.envelope.context.thread_id))
                        }
                        ActorEvent::EventRejected { .. } => {
                            Some((None, node.entry.envelope.context.thread_id))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        assert_eq!(
            recorded,
            [(Some("in the line".to_string()), line), (None, elsewhere)],
            "what is said in the line, recorded there, then the rejection of the other, in its thread"
        );
    }

    /// Issue 557: what is said in a thread opened enters there; once it is closed - by `run`, as it
    /// records it - nothing more is let in, its sender told why. An agent and a person alike open
    /// a thread at another thread (issue 649).
    #[tokio::test]
    async fn a_thread_takes_in_what_is_said_until_it_is_closed() {
        let alice = make_user("alice");
        let access: Arc<dyn AccessPolicy> = Arc::new(AllowAllPolicy::new());
        let channel = channel_with(&[&alice], Arc::clone(&access)).await;
        let alice_id = ActorId::User(alice.id);
        let system = SecurityContext::system();
        let line = ThreadId::line(channel.id);
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let thread = channel
            .open_thread_by_procedure(&system, ThreadSpec::new(origin))
            .await
            .expect("opened");
        // What `run` does with the changes the channel hands it.
        let (event_tx, _event_rx) = mpsc::channel(10);
        let applied = async || {
            let mut running = channel.running_actors(event_tx.clone());
            carry_out_requests(&channel, &mut running).await;
        };
        applied().await;
        let said = |text: &str| {
            Envelope::new(
                EventContext { sender_id: alice_id, thread_id: thread, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: alice_id,
                    content: Some(text.to_string()),
                    ..make_message(MessageId::new())
                }),
            )
        };
        assert_eq!(channel.try_admit(&said("while open")).await, Ok(()), "let in while it is open");
        let agent = SecurityContext::new(ActorId::Agent(AgentId::new()));
        let deeper = ThreadOrigin { thread, message: MessageId::new() };
        let opening = async |context: &SecurityContext| {
            let open = channel.is_open(deeper.thread);
            require_opening(access.as_ref(), context, &channel.channel(), deeper, open).await
        };
        opening(&agent).await.expect("an agent opens one at a thread");
        let person = SecurityContext::new(alice_id);
        opening(&person).await.expect("a person opens one at a thread as well");

        // Closing waits until `run` closed it, which the test carries out by hand.
        let closing = tokio::spawn({
            let (channel, system) = (Arc::clone(&channel), system.clone());
            async move { channel.close_thread_by_procedure(&system, thread).await }
        });
        time::sleep(Duration::from_millis(20)).await;
        assert!(!closing.is_finished(), "it waits until `run` closed it");
        assert_eq!(channel.try_admit(&said("being closed")).await, Ok(()), "until `run` closes it");
        applied().await;
        assert!(closing.await.unwrap().expect("closed"), "by its opener");
        assert!(!channel.close_thread_by_procedure(&system, thread).await.unwrap(), "closed once");
        assert_eq!(
            channel.try_admit(&said("once closed")).await,
            Err(Rejection::ThreadClosed),
            "nothing more once it is closed"
        );
        assert!(
            !channel.close_thread_by_procedure(&system, line).await.unwrap(),
            "and the line never"
        );
    }

    /// Issue 557: what is given to read is recorded to its recipient by name and to the users, and
    /// the recipient alone is asked to respond, for being given it.
    #[tokio::test]
    async fn something_given_to_read_asks_its_recipient_alone() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let stage = BriefStage::Given { at: Position::START };
        let (channel, thread) = with_a_delegate(&alice, &bob, stage).await;
        let answered = told_of_open(&channel, thread, Outcome::Answered).await;
        let hers = ActorId::User(alice.id);
        let his = ActorId::User(bob.id);
        let delegate = ActorId::Delegate(thread);
        let mut actors = none_running(&channel);
        let mut alices = handing(&mut actors, hers, Takes::Channel).await;
        let mut bobs = handing(&mut actors, his, Takes::Channel).await;
        let line = ThreadId::line(channel.id);
        let fits = Classification::CHANNEL_DEFAULT;
        let back = given(&channel, delegate, line, his, hers, fits, Some(answered));
        channel.process_envelope(back, &actors).await;
        let kinds = async |inbox: &mut Box<dyn EventReceiver>| {
            let mut kinds = Vec::new();
            while let Some(envelope) = inbox.try_recv().await {
                kinds.push(
                    envelope.event.request_reason().map_or(envelope.event.kind(), |_| "asked"),
                );
            }
            kinds
        };
        assert_eq!(kinds(&mut bobs).await, ["GivenToRead", "asked"], "given it, then asked");
        assert_eq!(kinds(&mut alices).await, ["GivenToRead"], "shown it, and not asked");
        let recorded = channel
            .reading_history(|history| {
                history
                    .entries()
                    .map(|node| {
                        let recorded = &node.entry;
                        let by = recorded.envelope.context.sender_id;
                        (recorded.event().clone(), by, recorded.recipients.clone())
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        let to_him_and_the_users =
            Recipients { named: vec![his], ..Recipients::participants(false) };
        assert!(
            matches!(
                recorded.as_slice(),
                [
                    ..,
                    (ActorEvent::GivenToRead { .. }, by, to_both),
                    (
                        ActorEvent::ResponseRequested { reason: RequestReason::Given, .. },
                        _,
                        to_him
                    ),
                ] if *by == delegate
                    && *to_both == to_him_and_the_users
                    && *to_him == Recipients::only(vec![his])
            ),
            "recorded to him by name and to the users, his request to him: {recorded:?}"
        );
    }

    /// Issue 417: what enters the channel is recorded with its sender and
    /// whom the moderator delivered it to - everybody, as every channel
    /// delivers, or some alone.
    #[tokio::test]
    async fn what_enters_is_recorded_with_its_sender_and_whom_it_went_to() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let said = |channel: &ChannelLoop, text: &str| {
            Envelope::new(
                EventContext { sender_id: ActorId::User(alice.id), ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: ActorId::User(alice.id),
                    content: Some(text.to_string()),
                    ..make_message(MessageId::new())
                }),
            )
        };
        let recorded = |channel: Arc<ChannelLoop>| async move {
            channel
                .reading_history(|history| {
                    history
                        .entries()
                        .find(|node| node.entry.event().said().is_some())
                        .map(|node| (node.entry.sender, node.entry.recipients.clone()))
                })
                .await
        };

        let everybody = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;
        everybody.let_in(said(&everybody, "hello"), &none_running(&everybody)).await;
        assert_eq!(
            recorded(Arc::clone(&everybody)).await,
            Some((ActorId::User(alice.id), Recipients::participants(true))),
            "as every channel delivers: to every participant"
        );

        let to_bob = channel_moderated_by(
            &[&alice, &bob],
            Arc::new(AskBack::mentioned(ActorId::User(bob.id))),
        )
        .await;
        to_bob.let_in(said(&to_bob, "psst"), &none_running(&to_bob)).await;
        assert_eq!(
            recorded(Arc::clone(&to_bob)).await,
            Some((ActorId::User(alice.id), Recipients::only(vec![ActorId::User(bob.id)]))),
            "to whom the moderator named"
        );
        let asked = to_bob
            .reading_history(|history| {
                history.last().map(|node| {
                    let recorded = &node.entry;
                    let by = recorded.envelope.context.sender_id;
                    (recorded.event().clone(), by, recorded.sender, recorded.recipients.clone())
                })
            })
            .await;
        assert!(
            matches!(
                asked,
                Some((
                    ActorEvent::ResponseRequested { reason: RequestReason::Mentioned },
                    by,
                    ActorId::System,
                    ref recipients
                )) if by == ActorId::User(alice.id)
                    && *recipients == Recipients::only(vec![ActorId::User(bob.id)])
            ),
            "and whom it asked to respond, after it, in the system's name, and why: {asked:?}"
        );
    }

    /// Issue 649: of a nudge and of a request to answer again, only a person's ends the quiet of
    /// its thread; an agent's of an agent in a quiet thread asks nobody, as anything else of a turn
    /// the cancel raced.
    #[tokio::test]
    async fn a_persons_nudge_or_retry_alone_ends_the_quiet_of_its_thread() {
        use caelumora_domain::chain::Node;
        use caelumora_domain::history::History;
        let alice = make_user("alice");
        let hers = ActorId::User(alice.id);
        let (agent, other) = (ActorId::Agent(AgentId::new()), ActorId::Agent(AgentId::new()));
        // Asks the other agent, as a nudge of it does: a quiet thread asks its users still (see
        // the security suite for an agent's nudge of a user there).
        let channel = channel_moderated_by(&[&alice], Arc::new(AskBack::mentioned(other))).await;
        let line = ThreadId::line(channel.id);
        let mut running = none_running(&channel);
        for id in [agent, other] {
            let with_turns = StandIn::new(id, "agent", ActorState::Idle);
            running.start(Arc::new(with_turns), Heard::default(), Position::START);
        }
        let from = |sender_id, event| {
            Envelope::new(EventContext { sender_id, ..channel.event_context() }, event)
        };
        let nudge = || ActorEvent::NudgeRequested { participant: other };
        let retry = || ActorEvent::RetryRequested {
            target: RetryTarget::Message(MessageId::new()),
            author: other,
        };
        let requests = |history: &History| {
            let request = |node: &&Node<Recorded>| {
                matches!(node.entry.event(), ActorEvent::ResponseRequested { .. })
            };
            history.entries().filter(request).count()
        };
        channel.cancel_actors_held(None);

        channel.let_in(from(agent, nudge()), &running).await;
        channel.let_in(from(agent, retry()), &running).await;
        assert!(channel.is_quiet(line), "an agent's nudge and retry leave the thread quiet");
        assert_eq!(channel.reading_history(requests).await, 0, "and ask no agent");
        channel.let_in(from(hers, nudge()), &running).await;
        assert!(!channel.is_quiet(line), "a person's nudge ends the quiet");
        assert_eq!(channel.reading_history(requests).await, 1, "and asks whom it names");
        channel.cancel_actors_held(None);
        channel.let_in(from(hers, retry()), &running).await;
        assert!(!channel.is_quiet(line), "and so does a person's request to answer again");
    }

    /// Issue 649: a quiet thread asks its users still - a request starts nothing of theirs -, and
    /// no agent, which it would set running after the cancel.
    #[tokio::test]
    async fn a_quiet_thread_asks_its_users_and_no_agent() {
        use caelumora_domain::chain::Node;
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let (hers, his) = (ActorId::User(alice.id), ActorId::User(bob.id));
        let agent = ActorId::Agent(AgentId::new());
        let asking =
            BTreeMap::from([(his, RequestReason::Mentioned), (agent, RequestReason::Mentioned)]);
        let channel = channel_moderated_by(&[&alice, &bob], Arc::new(AskBack(asking))).await;
        let line = ThreadId::line(channel.id);
        let mut running = none_running(&channel);
        let with_turns = StandIn::new(agent, "agent", ActorState::Idle);
        running.start(Arc::new(with_turns), Heard::default(), Position::START);
        channel.cancel_actors_held(None);
        let said = Message { sender_id: hers, ..make_message(MessageId::new()) };
        channel
            .let_in(
                Envelope::new(
                    EventContext { sender_id: hers, ..channel.event_context() },
                    ActorEvent::CompleteMessageGenerated(said),
                ),
                &running,
            )
            .await;

        assert!(channel.is_quiet(line), "what is said leaves the thread quiet");
        let requests = channel
            .reading_history(|history| {
                let request = |node: &Node<Recorded>| match node.entry.event() {
                    ActorEvent::ResponseRequested { .. } => {
                        Some(node.entry.recipients.named.clone())
                    }
                    _ => None,
                };
                history.entries().filter_map(request).collect::<Vec<_>>()
            })
            .await;
        assert_eq!(requests, [vec![his]], "bob alone");
    }

    /// Issue 417: what the channel delivers carries the position of its
    /// entry - the event as it entered, and the request to respond the
    /// channel records after it -, so that a client tells the live event
    /// from the item it reads later.
    #[tokio::test]
    async fn what_is_delivered_carries_the_position_of_its_entry() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let channel = channel_moderated_by(
            &[&alice, &bob],
            Arc::new(AskBack::mentioned(ActorId::User(bob.id))),
        )
        .await;
        let his = ActorId::User(bob.id);
        let mut running = none_running(&channel);
        let mut rx = handing(&mut running, his, Takes::Channel).await;
        let hers = ActorId::User(alice.id);
        let said = Message { sender_id: hers, ..make_message(MessageId::new()) };
        channel
            .let_in(
                Envelope::new(
                    EventContext { sender_id: hers, ..channel.event_context() },
                    ActorEvent::CompleteMessageGenerated(said),
                ),
                &running,
            )
            .await;

        let delivered = rx.try_recv().await.expect("delivered");
        let asked = rx.try_recv().await.expect("and he is asked");
        let (said_at, asked_at) = channel
            .reading_history(|history| {
                let at = |position: Option<Position>| {
                    position
                        .and_then(|seq| history.from(seq).next())
                        .map(|node| node.entry.event().clone())
                };
                (at(delivered.context.position), at(asked.context.position))
            })
            .await;
        assert!(
            matches!(said_at, Some(ActorEvent::CompleteMessageGenerated(_))),
            "the message, at its entry: {:?}",
            delivered.context.position
        );
        assert!(
            matches!(asked_at, Some(ActorEvent::ResponseRequested { .. })),
            "the request, at its own: {:?}",
            asked.context.position
        );
        assert!(
            matches!(
                asked.event,
                ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }
            ),
            "for the reason the moderator gave: {:?}",
            asked.event
        );
        assert!(asked.context.position > delivered.context.position, "recorded after it");
    }

    /// Issue 649: whom the moderator asks for different reasons is asked by a request of each
    /// reason, recorded in the order of the reasons, to all asked for it and to them alone.
    #[tokio::test]
    async fn whom_the_moderator_asks_for_two_reasons_is_asked_by_a_request_of_each() {
        use caelumora_domain::chain::Node;
        let (alice, bob, carol) = (make_user("alice"), make_user("bob"), make_user("carol"));
        let dave = make_user("dave");
        let (his, theirs) = (ActorId::User(bob.id), ActorId::User(carol.id));
        let daves = ActorId::User(dave.id);
        let asking = BTreeMap::from([
            (his, RequestReason::Mentioned),
            (daves, RequestReason::Mentioned),
            (theirs, RequestReason::Chosen),
        ]);
        let users = [&alice, &bob, &carol, &dave];
        let channel = channel_moderated_by(&users, Arc::new(AskBack(asking))).await;
        let mut running = none_running(&channel);
        let mut to_him = handing(&mut running, his, Takes::Channel).await;
        let mut to_them = handing(&mut running, theirs, Takes::Channel).await;
        let mut to_dave = handing(&mut running, daves, Takes::Channel).await;
        let hers = ActorId::User(alice.id);
        let said = Message { sender_id: hers, ..make_message(MessageId::new()) };
        channel
            .let_in(
                Envelope::new(
                    EventContext { sender_id: hers, ..channel.event_context() },
                    ActorEvent::CompleteMessageGenerated(said),
                ),
                &running,
            )
            .await;

        let requests = channel
            .reading_history(|history| {
                let request = |node: &Node<Recorded>| match node.entry.event() {
                    ActorEvent::ResponseRequested { reason } => {
                        Some((*reason, node.entry.recipients.named.iter().copied().collect()))
                    }
                    _ => None,
                };
                history.entries().filter_map(request).collect::<Vec<(_, BTreeSet<_>)>>()
            })
            .await;
        assert_eq!(
            requests,
            [
                (RequestReason::Chosen, BTreeSet::from([theirs])),
                (RequestReason::Mentioned, BTreeSet::from([his, daves]))
            ],
            "a request of each reason, the weaker first, each to all it asks"
        );
        for (inbox, reason) in [
            (&mut to_him, RequestReason::Mentioned),
            (&mut to_dave, RequestReason::Mentioned),
            (&mut to_them, RequestReason::Chosen),
        ] {
            inbox.try_recv().await.expect("what was said");
            let asked = inbox.try_recv().await.expect("and the request");
            assert_eq!(asked.event.request_reason(), Some(reason), "for their reason");
            assert!(inbox.try_recv().await.is_none(), "and no other");
        }
    }

    /// Asks nobody, and keeps what it was given.
    #[derive(Debug, Default)]
    struct Told(Mutex<Vec<Envelope>>);

    #[async_trait::async_trait]
    impl Moderator for Told {
        async fn route(&self, admitted: &Admitted) -> Routing {
            self.0.lock().unwrap().push(admitted.envelope().clone());
            Routing::default()
        }
        fn add_actor(&self, _: Arc<dyn Actor>) {}
        fn remove_actor(&self, _: ActorId) {}
    }

    /// Issue 658: a moderator routes what an actor sends into the channel and is admitted, never
    /// what the channel says itself - a thread opened and closed, someone taken into it and let go
    /// from it -, which goes to whom its recipients name, as it is recorded.
    #[tokio::test]
    async fn a_moderator_routes_what_an_actor_sends_and_never_what_the_channel_announces() {
        use tokio::sync::broadcast;
        let alice = make_user("alice");
        let told = Arc::new(Told::default());
        let channel = channel_moderated_by(&[&alice], Arc::<Told>::clone(&told)).await;
        let mut events = channel.observe();
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });
        let hers = ActorId::User(alice.id);
        let context = channel.context_of(hers);
        let line = ThreadId::line(channel.id());
        let origin = ThreadOrigin { thread: line, message: MessageId::new() };
        let spec = ThreadSpec::new(origin);
        let thread = channel.open_thread_by_procedure(&context, spec).await.expect("opened");
        channel.take_into_thread_by_procedure(&context, thread, hers).await.expect("taken in");
        let actor = channel.user_actor(alice.id).expect("hers");
        let said = Some("hello".to_string());
        actor.send_message(Some(thread), said, None, Vec::new()).await.expect("sent");

        /// Takes the kinds of what is delivered into `delivered`, up to the first of kind `last`.
        async fn until(
            events: &mut broadcast::Receiver<Envelope>,
            last: &str,
            delivered: &mut Vec<String>,
        ) {
            let taking = async {
                loop {
                    let kind = events.recv().await.expect("open").event.kind().to_string();
                    let done = kind == last;
                    delivered.push(kind);
                    if done {
                        break;
                    }
                }
            };
            time::timeout(Duration::from_secs(5), taking).await.expect("delivered");
        }
        let mut delivered = Vec::new();
        let said = ActorEvent::CompleteMessageGenerated(make_message(MessageId::new())).kind();
        until(&mut events, said, &mut delivered).await;
        let left = channel.let_go_from_thread(hers, thread, &context).await.expect("let go");
        assert!(left.carried_out().await, "she left the thread");
        assert!(channel.close_thread_by_procedure(&context, thread).await.expect("closed"));
        let closed = ActorEvent::ThreadClosed { thread }.kind();
        until(&mut events, closed, &mut delivered).await;

        let routed: Vec<ActorEvent> =
            told.0.lock().unwrap().iter().map(|envelope| envelope.event.clone()).collect();
        assert!(
            routed.iter().any(|event| matches!(event, ActorEvent::CompleteMessageGenerated(_))),
            "what she said is routed"
        );
        assert!(
            routed.iter().all(|event| event.sent_by() != SentBy::Channel),
            "no announcement is: {:?}",
            routed.iter().map(ActorEvent::kind).collect::<Vec<_>>()
        );
        let joined = ActorEvent::ParticipantJoined {
            participant: hers,
            name: String::new(),
            into_channel: false,
        };
        let left = ActorEvent::ParticipantLeft {
            participant: hers,
            name: String::new(),
            until: Position::START,
            out_of_channel: false,
        };
        let opened = ActorEvent::ThreadOpened { thread, origin };
        for announced in [opened.kind(), joined.kind(), left.kind(), closed] {
            let delivered_it = delivered.iter().any(|kind| kind == announced);
            assert!(delivered_it, "{announced} is delivered: {delivered:?}");
        }
        running.abort();
    }

    /// Issue 417: what only its sender's owner sees enters the channel and is recorded with it, and
    /// reaches nobody else - neither the moderator, which decides on what everybody may see, nor a
    /// participant who may not read its sender's context; a message of which nothing is published
    /// is recorded where the rule sends it, for whoever may read that context to find - its hidden
    /// call (issue 651) as its reasoning that is the owner's (issue 630).
    #[tokio::test]
    async fn what_only_its_owner_sees_is_recorded_and_given_to_its_context_readers_alone() {
        use caelumora_domain::confidentiality::Visibility;
        use caelumora_domain::operation::CallVisibility;
        let alice = make_user("alice");
        let told = Arc::new(Told::default());
        let channel = channel_moderated_by(&[&alice], Arc::<Told>::clone(&told)).await;
        let hers = ActorId::User(alice.id);
        let mut running = none_running(&channel);
        let mut rx = handing(&mut running, hers, Takes::Channel).await;
        let agent = ActorId::Agent(AgentId::new());
        let hidden = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            visibility: CallVisibility::HIDDEN,
            ..make_tool_call("look")
        };
        let thinking = Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![hidden],
            content: None,
            ..make_message(MessageId::new())
        };
        let said = |message: Message| {
            Envelope::new(
                EventContext { sender_id: agent, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(message),
            )
        };
        let parts = |event: &ActorEvent| match event {
            ActorEvent::CompleteMessageGenerated(m) => {
                (m.content.clone(), m.reasoning.clone(), m.tool_calls.len())
            }
            other => panic!("expected a message, got {}", other.kind()),
        };
        let recorded = || async {
            let last = channel
                .reading_history(|history| history.last().expect("recorded").entry.clone())
                .await;
            (
                last.event()
                    .said()
                    .map(|m| (m.content.clone(), m.reasoning.clone(), m.tool_calls.len())),
                last.recipients,
            )
        };

        channel
            .let_in(
                said(Message { content: Some("found it".to_string()), ..thinking.clone() }),
                &running,
            )
            .await;
        assert_eq!(
            parts(&rx.try_recv().await.expect("delivered").event),
            (Some("found it".to_string()), None, 0),
            "alice is given what everybody may see"
        );
        assert_eq!(
            told.0.lock().unwrap().iter().map(|e| parts(&e.event)).collect::<Vec<_>>(),
            [(Some("found it".to_string()), None, 0)],
            "and so is the moderator"
        );
        assert_eq!(
            recorded().await,
            (
                Some((Some("found it".to_string()), Some("weighing".to_string()), 1)),
                Recipients::participants(true)
            ),
            "the channel records it whole"
        );

        channel.let_in(said(Message { reasoning: None, ..thinking.clone() }), &running).await;
        assert!(rx.try_recv().await.is_none(), "nothing of its hidden call for alice");
        assert_eq!(told.0.lock().unwrap().len(), 1, "nor to decide on");
        assert_eq!(
            recorded().await,
            (Some((None, None, 1)), Recipients::participants(false)),
            "recorded whole, where the rule sends it, for whoever may read its sender's context"
        );

        channel.let_in(said(thinking), &running).await;
        assert!(rx.try_recv().await.is_none(), "nothing of it for alice, who may not read it");
        assert_eq!(told.0.lock().unwrap().len(), 1, "nor for the moderator");
        assert_eq!(
            recorded().await,
            (Some((None, Some("weighing".to_string()), 1)), Recipients::participants(false)),
            "recorded whole, where the rule sends it, for whoever may read its sender's context"
        );
    }

    /// Issue 404: what others hear of a message is announced with the message once it is stored, as
    /// news of the channel, with its thread; a step of a plan, the results of an agent's work
    /// (issue 652) or what is said in another thread than the line without mentioning a user
    /// (issue 557) is not.
    #[tokio::test]
    async fn what_others_hear_is_announced_once_it_is_stored() {
        use crate::session::testing::{running_session_of_a_user, spec, test_kernel};
        use caelumora_domain::channel::{Channel, Said, SAID};
        use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let channel = session.create_channel(&ctx, spec("side", vec![])).await.unwrap();
        let owner = ctx.initiator_id;
        let said = |message: &Message| {
            Envelope::new(
                EventContext { sender_id: owner, ..channel.event_context() },
                ActorEvent::CompleteMessageGenerated(message.clone()),
            )
        };
        let heard = Message { sender_id: owner, ..make_message(MessageId::new()) };
        let step = Message { id: MessageId::new(), internal: true, ..heard.clone() };
        let work = ToolCallResult::of(
            &make_tool_call("search"),
            ToolResultStatus::Ok,
            "found".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        let results = Message {
            id: MessageId::new(),
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![work],
            ..heard.clone()
        };
        let aside = Message { id: MessageId::new(), ..heard.clone() };
        let mentioning = Message { id: MessageId::new(), addressees: vec![owner], ..heard.clone() };
        let agent = ActorId::Agent(AgentId::new());
        let addressing = Message { id: MessageId::new(), addressees: vec![agent], ..heard.clone() };
        let mut rx = kernel.event_bus().subscribe_all();

        for message in [&heard, &step, &results] {
            channel.append_history(&said(message), Audience::Everybody).await;
        }
        let thread_id = ThreadId::new();
        for message in [&aside, &mentioning, &addressing] {
            let in_thread = said(message);
            let context = EventContext { thread_id, ..in_thread.context };
            channel.append_history(&Envelope { context, ..in_thread }, Audience::Everybody).await;
        }

        let announced: Vec<(MessageId, ThreadId)> = rx
            .drain()
            .await
            .iter()
            .filter_map(|event| event.about::<Channel>().filter(|((_, id), _)| *id == channel.id()))
            .filter_map(|(_, change)| change.data::<Said>(SAID))
            .map(|said| (said.message.id, said.thread))
            .collect();
        let line = ThreadId::line(channel.id());
        assert_eq!(
            announced,
            [(heard.id, line), (mentioning.id, thread_id)],
            "the words others hear in the line, and a mention of a user in another thread, with its \
             thread"
        );
        assert_eq!(channel.history().await.len(), 6, "though every one is kept");
    }

    /// Issue 626: what was queued as the channel took an envelope is taken with it, the pieces of
    /// each sender's partial message taken in by its last envelope - past what another sent in
    /// between, which keeps its place, but not past another envelope of its own -; what arrives
    /// while they are taken waits for the next round.
    #[test]
    fn the_queued_pieces_of_a_partial_message_are_taken_as_one() {
        use caelumora_domain::actor::testing::context_in;
        let context = context_in(ChannelId::new());
        let talker = ActorId::Agent(AgentId::new());
        let other = ActorId::Agent(AgentId::new());
        let partial = |sender: ActorId, text: &str| {
            let piece = Message {
                sender_id: sender,
                role: MessageRole::Assistant,
                content: Some(text.to_string()),
                ..make_message(MessageId::new())
            };
            Envelope::new(
                EventContext { sender_id: sender, ..context.clone() },
                ActorEvent::PartialMessageGenerated(piece),
            )
        };
        let started = |sender: ActorId| {
            Envelope::new(
                EventContext { sender_id: sender, ..context.clone() },
                ActorEvent::ResponseStarted { turn_id: TurnId::new() },
            )
        };
        let (tx, mut queue) = mpsc::channel(INPUT_CAPACITY);
        for envelope in [
            partial(talker, "lo"),
            started(other),
            partial(talker, ", "),
            partial(other, "Hi"),
            partial(talker, "world"),
            started(talker),
            partial(talker, "again"),
        ] {
            tx.try_send(envelope).expect("room");
        }
        let taken = taken_together(partial(talker, "Hel"), &mut queue);
        tx.try_send(partial(talker, "!")).expect("room");

        let said: Vec<_> = taken
            .iter()
            .map(|envelope| match &envelope.event {
                ActorEvent::PartialMessageGenerated(message) => {
                    (envelope.context.sender_id, message.content.clone().unwrap_or_default())
                }
                event => (envelope.context.sender_id, event.kind().to_string()),
            })
            .collect();
        let as_said = |sender, text: &str| (sender, text.to_string());
        assert_eq!(
            said,
            [
                as_said(talker, "Hello, world"),
                as_said(other, "ResponseStarted"),
                as_said(other, "Hi"),
                as_said(talker, "ResponseStarted"),
                as_said(talker, "again"),
            ],
            "the pieces of each sender as one, every sender's envelopes in their order"
        );
        let next = queue.try_recv().expect("what arrived later is queued still");
        let ActorEvent::PartialMessageGenerated(message) = &next.event else {
            panic!("a partial, got {}", next.event.kind())
        };
        assert_eq!(message.content.as_deref(), Some("!"), "for the next round");
    }
}
