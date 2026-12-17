//! Delegating into the threads of a running channel (issue 557): a brief given by a thread's
//! delegate to its recipient, and what came of it brought back to its giver where the thread was
//! opened - each thread's delegation kept in the channel's state, which its
//! `ChannelStateController` writes.

use super::actors::ChannelActor;
use super::running::RunningActors;
use super::ResolvedParticipant;
use super::{ChannelError, ChannelLoop, ChannelLoopChange, TakenIn};
use crate::actor::delegate::DelegateActor;
use anyhow::{anyhow, Result};
use arc_swap::ArcSwap;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{
    Brief, BriefStage, ChannelState, Circle, Delegation, Opening, ThreadId, ThreadOrigin, Word,
};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::work::TurnId;
use caelumora_security::{SecurityContext, Verb};
use std::any::Any;
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use tracing::{debug, warn};

impl ChannelLoop {
    /// Has the delegate of `thread` give its recipient `recipient` the brief `brief` to read on
    /// behalf of whom `context` acts for - its caller, the giver -, given at `from`, the message
    /// carrying its call in the thread it is given from, and bring what came of it back to them
    /// where the thread was opened, naming that message (`GivenBack`, issue 690); it waits behind a
    /// brief still open. Asked: that the giver reads the channel; that the thread is not closed and
    /// was opened at another, its circle closed (issue 602); that it is given from the thread it
    /// was opened at, where what comes of the brief is given back (`Opening::require_given_from`,
    /// issue 690); that the recipient has turns of its own and runs in it, and the giver where it
    /// was opened; that a thread delegated into before is delegated by the same giver to the same
    /// recipient, and was not let go (issue 598); that the thread is not quiet after a cancel; that
    /// `turn`, the giver's turn that gives it, if a turn gives it, did not give the thread's last
    /// brief (issue 616) - what comes of a brief is given to read between the giver's turns, so
    /// that a turn gives a thread one brief. The brief is classified as the channel is, and both
    /// directions answer the chain `context` belongs to (its initiator). Returns once `run` has
    /// recorded the brief, so that one delegated in the turn that read what came of the last is the
    /// giver's word before that turn ends.
    ///
    /// # Errors
    /// `ChannelError::Forbidden`, `ThreadNotOpen`, `OpenCircle`, `NotInThread`, `ThreadQuiet`,
    /// `NotWhereOpened`, `DelegatedOtherwise`, `DelegationLetGo` or `BriefedInTurn`.
    pub async fn delegate(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
        recipient: ActorId,
        brief: String,
        from: ThreadOrigin,
        turn: Option<TurnId>,
    ) -> Result<()> {
        self.require(context, Verb::Get, "delegating in").await?;
        let not_open = || ChannelError::ThreadNotOpen { thread, channel: self.id };
        let opened = self.thread(thread).ok_or_else(not_open)?;
        let opening = opened.opening().ok_or_else(not_open)?;
        // Into a closed circle alone (issue 602): what answers a brief is the recipient's turn.
        if opening.circle == Circle::Open {
            return Err(ChannelError::OpenCircle { thread, channel: self.id }.into());
        }
        // Where a thread was opened never changes: asked here once, not again by `run`.
        let elsewhere = || ChannelError::NotWhereOpened { thread, channel: self.id };
        opening.require_given_from(from.thread).map_err(|_| elsewhere())?;
        let giver = context.caller_id;
        let origin = opening.origin.thread;
        let not_in = |participant, thread| ChannelError::NotInThread {
            participant,
            thread,
            channel: self.id,
        };
        // One with turns of its own: what comes of a brief is the turn that answers it, which a
        // person has not.
        if !self.has_turns(recipient) || !self.runs_in(recipient, thread) {
            return Err(not_in(recipient, thread).into());
        }
        if !self.runs_in(giver, origin) {
            return Err(not_in(giver, origin).into());
        }
        // Delegating does not wake a thread, so that a giver cannot undo a user's cancel.
        if self.is_quiet(thread) {
            return Err(ChannelError::ThreadQuiet { thread, channel: self.id }.into());
        }
        if !self.delegated_alike(thread, giver, recipient).await {
            return Err(ChannelError::DelegatedOtherwise { thread, channel: self.id }.into());
        }
        let held = self.delegation(thread).await;
        if held.as_ref().is_some_and(Delegation::is_let_go) {
            return Err(ChannelError::DelegationLetGo { thread, channel: self.id }.into());
        }
        if let Some(held) = held {
            let briefed = || ChannelError::BriefedInTurn { thread, channel: self.id };
            held.require_one_brief_per_turn(turn).map_err(|_| briefed())?;
        }
        let message = Message {
            id: MessageId::new(),
            sender_id: giver,
            sender_name: self.name_of(giver).await,
            role: MessageRole::User,
            content: Some(brief),
            ..Message::new(self.classification())
        };
        let brief = Brief { message, calling_message: from.message, stage: BriefStage::Waiting };
        let briefs = VecDeque::from([brief]);
        let delegation = Delegation {
            giver,
            recipient,
            initiator: context.initiator_id,
            briefs,
            word: Word::NotDue,
            briefed_in: turn,
        };
        let delegating = ChannelLoopChange::Delegate(thread, delegation, context.clone());
        if !self.request(delegating).carried_out().await {
            return Err(self.not_taken(thread, turn).await.into());
        }
        debug!("{} delegates into thread {} of channel {}", giver, thread, self.id);
        Ok(())
    }

    /// How `thread` was opened, if it is open and not the line (issue 557): where it hangs, by
    /// whom, its circle and the agents it owns - what the work on a sub-agent asks where it was
    /// started (issue 690).
    pub fn opening_of(&self, thread: ThreadId) -> Option<Opening> {
        self.thread(thread)?.opening().cloned()
    }

    /// What was delegated into `thread`, if it is still open and was delegated into (issue 557):
    /// its giver, its recipient and its briefs, answered or not, as the channel's state holds them
    /// now - what the work on a sub-agent asks whose it is.
    pub async fn delegation(&self, thread: ThreadId) -> Option<Delegation> {
        let delegation = |state: &ChannelState| state.held(thread)?.delegation.clone();
        self.state.read(delegation).await
    }

    /// Why `run` did not take a brief into `thread` given in `turn` (`hand_to_delegate`), asked as
    /// it answered: its delegation let go meanwhile (issue 598), the thread closed, a brief given
    /// meanwhile in the same turn (issue 616), or else delegated otherwise - or the channel
    /// stopped, which leaves the thread as not open to whom asks again.
    async fn not_taken(&self, thread: ThreadId, turn: Option<TurnId>) -> ChannelError {
        let channel = self.id;
        if !self.is_open(thread) {
            return ChannelError::ThreadNotOpen { thread, channel };
        }
        match self.delegation(thread).await {
            Some(held) if held.is_let_go() => ChannelError::DelegationLetGo { thread, channel },
            Some(held) if held.require_one_brief_per_turn(turn).is_err() => {
                ChannelError::BriefedInTurn { thread, channel }
            }
            _ => ChannelError::DelegatedOtherwise { thread, channel },
        }
    }

    /// The threads not closed whose delegation was let go (issue 598,
    /// `ChannelState::delegations_let_go`): what is still to be closed with the agent it owns.
    pub(crate) async fn delegations_let_go(&self) -> Vec<ThreadId> {
        self.state.read(ChannelState::delegations_let_go).await
    }

    /// Whether `giver` may delegate into `thread` to `recipient` (`ThreadState::delegates_alike`):
    /// a thread opened that `run` has not recorded yet is delegated into by nobody.
    async fn delegated_alike(&self, thread: ThreadId, giver: ActorId, recipient: ActorId) -> bool {
        let alike = |state: &ChannelState| {
            state.threads.get(&thread).map(|held| held.delegates_alike(giver, recipient))
        };
        self.state.read(alike).await.is_none_or(|alike| alike)
    }

    /// Has the channel's state record `delegation`'s briefs behind those of the delegation of
    /// `thread`, or as its delegation if it has none, where the thread is open - a delegation begun
    /// so announced with it in the line in the name of `by`'s caller, the giver (`ThreadDelegated`,
    /// issue 621; `ChannelStateController::delegate`), and delivered. Then has its delegate
    /// follow - starting it if it does not run, built from what was just stored -, so that the
    /// brief it gives comes after the announcement. For `run` alone, which carries out what
    /// `delegate` asked, one change after the other. Whether it was taken: a thread no longer open,
    /// delegated otherwise since, whose delegation was let go since (issue 598), or whose last
    /// brief the turn that gives it gave since (issue 616), takes nothing - the brief is dropped,
    /// logged.
    pub(super) async fn hand_to_delegate(
        &self,
        thread: ThreadId,
        delegation: Delegation,
        by: SecurityContext,
        running: &RunningActors,
    ) -> bool {
        let taken = match self.is_open(thread) {
            true => {
                let recipient_name = self.name_of(delegation.recipient).await;
                let announcing =
                    self.controllers.answering(&self.channel(), &by, ThreadId::line(self.id)).await;
                self.state.delegate(thread, delegation, &announcing, recipient_name).await
            }
            false => None,
        };
        let Some((held, begun)) = taken else {
            warn!("A brief into thread {} of channel {} is dropped", thread, self.id);
            return false;
        };
        if let Some(begun) = begun {
            self.deliver_announcement(begun, running).await;
        }
        match self.delegate_of(thread) {
            Some(delegate) => delegate.sync(held),
            None => self.start_delegate(thread).await,
        }
        true
    }

    /// Has the delegate of `thread`, if it runs, follow `delegation` as the channel's state holds
    /// it now (`DelegateActor::sync`).
    pub(super) fn sync_delegate(&self, thread: ThreadId, delegation: &Delegation) {
        if let Some(delegate) = self.delegate_of(thread) {
            delegate.sync(delegation.clone());
        }
    }

    /// Starts the delegates of the threads with briefs still to answer, as the channel starts -
    /// after its threads are built and what changed while it did not run is reconciled, before
    /// its participants: each reads on from where its open brief was given (`DelegateActor`). A
    /// delegation let go and not ended yet is announced again (issue 598).
    pub(super) async fn start_delegates(&self) {
        let delegated: Vec<ThreadId> = self
            .state
            .read(|state| {
                state
                    .threads
                    .iter()
                    .filter(|(_, held)| !held.closed)
                    .filter(|(_, held)| {
                        held.delegation.as_ref().is_some_and(|d| !d.briefs.is_empty())
                    })
                    .map(|(thread, _)| *thread)
                    .collect()
            })
            .await;
        for thread in delegated {
            self.start_delegate(thread).await;
        }
        for thread in self.delegations_let_go().await {
            self.channel.announce_delegation_let_go(thread);
        }
    }

    /// Starts the delegate of `thread`, in it: by `run`, as a brief is delegated into the thread,
    /// or as the channel is built - either of which changes who runs in the channel itself -, so
    /// that it is taken in at once and found by what `run` carries out after it (issue 659).
    async fn start_delegate(&self, thread: ThreadId) {
        let resolved = ResolvedParticipant::delegate(thread, self.session_id, self.id);
        let threads = Arc::new(ArcSwap::from_pointee(BTreeSet::from([thread])));
        let delegate = match self.create_actor(&resolved, &threads).await {
            Ok(delegate) => Arc::from(delegate),
            Err(e) => {
                warn!(
                    "The delegate of thread {} of channel {} cannot start: {:#}",
                    thread, self.id, e
                );
                return;
            }
        };
        let adopted = ChannelActor { actor: delegate, participant: resolved, threads };
        self.take_in_actor(&adopted);
        drop(self.request(ChannelLoopChange::Start(adopted, TakenIn::Already, None, None)));
    }

    /// The delegate of `thread`, built from what the channel's state holds of its delegation, and
    /// where the thread was opened.
    ///
    /// # Errors
    /// If the state holds no delegation of `thread`, or `thread` is the line.
    pub(super) async fn build_delegate(&self, thread: ThreadId) -> Result<DelegateActor> {
        let held = self.state.read(|state| state.threads.get(&thread).cloned()).await;
        let origin = held
            .as_ref()
            .and_then(|held| held.opening.as_ref())
            .map(|opening| opening.origin.thread);
        let delegation = held.and_then(|held| held.delegation);
        let (Some(origin), Some(delegation)) = (origin, delegation) else {
            return Err(anyhow!("Thread {} of channel {} has no delegation", thread, self.id));
        };
        let name = self.name_of(delegation.recipient).await;
        let prompts = Arc::clone(self.runtime.prompts());
        let ids = (self.session_id, self.id);
        Ok(DelegateActor::new(thread, origin, ids.0, ids.1, delegation, name, prompts))
    }

    /// The delegate of `thread`, if it was taken in.
    fn delegate_of(&self, thread: ThreadId) -> Option<Arc<DelegateActor>> {
        let actor = self.actor(ActorId::Delegate(thread))?;
        let any_actor: Arc<dyn Any + Send + Sync> = actor;
        Arc::downcast::<DelegateActor>(any_actor).ok()
    }

    /// Lets the delegate of `thread` go, as its thread is closed: out of the channel as an actor
    /// is let go (`drop_actor`), and its task out of `running` (`RunningActors::forget`) - which
    /// closes its inbox; closing the thread drops its delegation from the channel's state
    /// (`ChannelStateController::close`). An internal actor of the channel: nothing announced.
    pub(super) fn let_delegate_go(&self, thread: ThreadId, running: &mut RunningActors) {
        let delegate = ActorId::Delegate(thread);
        self.drop_actor(delegate);
        running.forget(delegate);
    }
}
