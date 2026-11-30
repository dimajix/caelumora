//! Delegating into the threads of a running channel (issue 557): a brief given by a thread's
//! delegate to its recipient, and what came of it brought back to its giver where the thread was
//! opened - each thread's delegation kept in the channel's state, which the channel alone writes.

use super::run::RunningActor;
use super::ResolvedParticipant;
use super::{ChannelActor, ChannelError, ChannelLoop, ChannelLoopChange};
use crate::actor::delegate::DelegateActor;
use anyhow::{anyhow, Result};
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::channel::{
    Brief, BriefStage, Channel, Circle, Delegated, Delegation, ThreadId, Word,
};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::store::Stored;
use caelumora_security::{ActionType, SecurityContext};
use std::any::Any;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use tracing::{debug, warn};

impl ChannelLoop {
    /// Has the delegate of `thread` give its recipient `recipient` the brief `brief` to read on
    /// behalf of whom `context` acts for - its caller, the giver -, and bring what came of it back
    /// to them where the thread was opened; it waits behind a brief still open. Asked: that the
    /// giver reads the channel; that the thread is not closed and was opened at another, its circle
    /// closed (issue 602); that the recipient runs in it and the giver where it was opened; that a
    /// thread delegated into before is delegated by the same giver to the same recipient, and was
    /// not let go (issue 598); that the thread is not quiet after a cancel. The brief is classified
    /// as the channel is, and both directions answer the chain `context` belongs to (its
    /// initiator). Returns once `run` has recorded the brief, so that one delegated in the turn
    /// that read what came of the last is the giver's word before that turn ends.
    ///
    /// # Errors
    /// `ChannelError::Forbidden`, `ThreadNotOpen`, `OpenCircle`, `NotInThread`, `ThreadQuiet`,
    /// `DelegatedOtherwise` or `DelegationLetGo`.
    pub async fn delegate(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
        recipient: ActorId,
        brief: String,
    ) -> Result<()> {
        self.require(
            context,
            |attributes| ActionType::get(Channel::KIND, attributes),
            "delegating in",
        )
        .await?;
        let not_open = || ChannelError::ThreadNotOpen { thread, channel: self.id };
        let opened = self.thread(thread).ok_or_else(not_open)?;
        let opening = opened.opening().ok_or_else(not_open)?;
        // Into a closed circle alone (issue 602): what answers a brief is the recipient's turn.
        if opening.circle == Circle::Open {
            return Err(ChannelError::OpenCircle { thread, channel: self.id }.into());
        }
        let giver = context.caller_id;
        let origin = opening.origin.thread;
        let not_in = |participant, thread| ChannelError::NotInThread {
            participant,
            thread,
            channel: self.id,
        };
        // An agent: what comes of a brief is the turn that answers it, which a person has not.
        if !matches!(recipient, ActorId::Agent(_)) || !self.runs_in(recipient, thread) {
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
        if self.delegation(thread).await.is_some_and(|held| held.is_let_go()) {
            return Err(ChannelError::DelegationLetGo { thread, channel: self.id }.into());
        }
        let message = Message {
            id: MessageId::new(),
            sender_id: giver,
            sender_name: self.name_of(giver).await,
            role: MessageRole::User,
            content: Some(brief),
            ..Message::new(self.classification())
        };
        let brief = Brief { message, stage: BriefStage::Waiting };
        let briefs = VecDeque::from([brief]);
        let delegation = Delegation {
            giver,
            recipient,
            initiator: context.initiator_id,
            briefs,
            word: Word::NotDue,
        };
        let delegating = ChannelLoopChange::Delegate(thread, delegation, context.clone());
        if !self.request(delegating).carried_out().await {
            return Err(self.not_taken(thread).await.into());
        }
        debug!("{} delegates into thread {} of channel {}", giver, thread, self.id);
        Ok(())
    }

    /// What was delegated into `thread`, if it is still open and was delegated into (issue 557):
    /// its giver, its recipient and its briefs, answered or not, as the channel's state holds them
    /// now - what the work on a sub-agent asks whose it is.
    pub async fn delegation(&self, thread: ThreadId) -> Option<Delegation> {
        let state = self.state.lock().await;
        state.threads.get(&thread).filter(|held| !held.closed)?.delegation.clone()
    }

    /// Why `run` did not take a brief into `thread` (`hand_to_delegate`), asked as it answered: its
    /// delegation let go meanwhile (issue 598), the thread closed, or else delegated otherwise -
    /// or the channel stopped, which leaves the thread as not open to whom asks again.
    async fn not_taken(&self, thread: ThreadId) -> ChannelError {
        let channel = self.id;
        if !self.is_open(thread) {
            return ChannelError::ThreadNotOpen { thread, channel };
        }
        match self.delegation(thread).await {
            Some(held) if held.is_let_go() => ChannelError::DelegationLetGo { thread, channel },
            _ => ChannelError::DelegatedOtherwise { thread, channel },
        }
    }

    /// The threads not closed whose delegation was let go (issue 598,
    /// `ChannelState::delegations_let_go`): what is still to be closed with the agent it owns.
    pub(crate) async fn delegations_let_go(&self) -> Vec<ThreadId> {
        self.state.lock().await.delegations_let_go()
    }

    /// Whether `giver` may delegate into `thread` to `recipient` (`ThreadState::delegates_alike`):
    /// a thread opened that `run` has not recorded yet is delegated into by nobody.
    async fn delegated_alike(&self, thread: ThreadId, giver: ActorId, recipient: ActorId) -> bool {
        let state = self.state.lock().await;
        state.threads.get(&thread).is_none_or(|held| held.delegates_alike(giver, recipient))
    }

    /// Records `delegation`'s briefs behind those of the delegation of `thread`, or as its
    /// delegation if it has none (`ThreadState::delegate`), and stores them; a delegation begun so
    /// (`Delegated::Begun`) is announced in the line in the name of `by`'s caller, the giver
    /// (`ThreadDelegated`, issue 621). Then has its delegate follow - starting it if it does not
    /// run, built from what was just stored -, so that the brief it gives comes after the
    /// announcement. For `run` alone, which carries out what `delegate` asked, one change after
    /// the other. Whether it was taken: a thread no longer open, delegated otherwise since, or
    /// whose delegation was let go since (issue 598), takes nothing - the brief is dropped, logged.
    pub(super) async fn hand_to_delegate(
        &self,
        thread: ThreadId,
        delegation: Delegation,
        by: SecurityContext,
        running: &HashMap<ActorId, RunningActor>,
    ) -> bool {
        let (held, delegated) = {
            let mut state = self.state.lock().await;
            let open = self.is_open(thread);
            let mut taken = None;
            if let Some(held) = state.threads.get_mut(&thread).filter(|_| open) {
                let delegated = held.delegate(delegation);
                if delegated != Delegated::Refused {
                    taken = held.delegation.clone().map(|delegation| (delegation, delegated));
                }
            }
            let Some(taken) = taken else {
                warn!("A brief into thread {} of channel {} is dropped", thread, self.id);
                return false;
            };
            if let Err(e) = self.store_state(&mut state).await {
                warn!("Cannot store the delegation into thread {}: {}", thread, e);
            }
            taken
        };
        if delegated == Delegated::Begun {
            let recipient = held.recipient;
            let recipient_name = self.name_of(recipient).await;
            let delegated = ActorEvent::ThreadDelegated { thread, recipient, recipient_name };
            self.announce(delegated, by, ThreadId::line(self.id), running).await;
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
        let delegated: Vec<ThreadId> = {
            let state = self.state.lock().await;
            state
                .threads
                .iter()
                .filter(|(_, held)| !held.closed)
                .filter(|(_, held)| held.delegation.as_ref().is_some_and(|d| !d.briefs.is_empty()))
                .map(|(thread, _)| *thread)
                .collect()
        };
        for thread in delegated {
            self.start_delegate(thread).await;
        }
        for thread in self.delegations_let_go().await {
            self.channel.announce_delegation_let_go(thread);
        }
    }

    /// Starts the delegate of `thread`, in it.
    async fn start_delegate(&self, thread: ThreadId) {
        let resolved = ResolvedParticipant::delegate(thread, self.session_id, self.id);
        if let Err(e) = self.add_actor(resolved, BTreeSet::from([thread]), None, None).await {
            warn!("The delegate of thread {} of channel {} cannot start: {:#}", thread, self.id, e);
        }
    }

    /// The delegate of `thread`, built from what the channel's state holds of its delegation, and
    /// where the thread was opened.
    ///
    /// # Errors
    /// If the state holds no delegation of `thread`, or `thread` is the line.
    pub(super) async fn build_delegate(&self, thread: ThreadId) -> Result<DelegateActor> {
        let state = self.state.lock().await;
        let held = state.threads.get(&thread);
        let origin =
            held.and_then(|held| held.opening.as_ref()).map(|opening| opening.origin.thread);
        let delegation = held.and_then(|held| held.delegation.clone());
        drop(state);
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
    /// is let go (`drop_actor`), its task out of `running` - which closes its inbox - and its
    /// delegation out of the channel's state, what was open dropped. An internal actor of the
    /// channel: nothing announced.
    pub(super) async fn let_delegate_go(
        &self,
        thread: ThreadId,
        running: &mut HashMap<ActorId, RunningActor>,
    ) {
        let delegate = ActorId::Delegate(thread);
        let taken_in = self.actors.load().get(&delegate).cloned();
        if let Some(ChannelActor { actor, threads, .. }) = taken_in {
            self.drop_actor(delegate, &actor, &threads.load());
        }
        running.remove(&delegate);
        if let Some(held) = self.state.lock().await.threads.get_mut(&thread) {
            held.delegation = None;
        }
    }
}
