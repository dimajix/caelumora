//! An actor that stands in a channel or before a moderator and does nothing (issue 372): for the
//! tests of what a channel or a moderator does with its participants - whom it finds, wakes or
//! cancels - where who they are does not matter and no agent has to be stored: with turns of its
//! own and taking in its threads, as an agent (`StandIn::new`), without turns
//! (`StandIn::without_turns`), or without turns and taking in the whole channel, as a person's
//! frontend (`StandIn::watching`). An agent the kernel builds itself is a `ScriptedAgent`.

use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Turns};
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorId, ActorState, Envelope};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::history::Takes;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use std::sync::atomic::{AtomicBool, Ordering};

/// An actor that does nothing: in the state it is put in until it is woken, then idle. It keeps
/// whether it was woken or cancelled. It has turns of its own and takes in its threads, unless it
/// is built otherwise (`StandIn::without_turns`, `StandIn::watching`).
#[derive(Debug)]
pub(crate) struct StandIn {
    id: ActorId,
    name: Name,
    state: ActorState,
    /// Whether it has turns of its own (`Actor::turns`).
    has_turns: bool,
    /// How it takes in its channel (`Actor::takes`).
    takes: Takes,
    woken: AtomicBool,
    cancelled: AtomicBool,
}

impl StandIn {
    /// The actor `id`, called `name`, in `state`, with turns of its own.
    ///
    /// # Panics
    /// If `name` is no valid name.
    pub(crate) fn new(id: ActorId, name: &str, state: ActorState) -> Self {
        Self {
            id,
            name: Name::new(name).expect("a name"),
            state,
            has_turns: true,
            takes: Takes::Threads,
            woken: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        }
    }

    /// The actor `id`, called `name`, without turns of its own, taking in its threads.
    ///
    /// # Panics
    /// If `name` is no valid name.
    pub(crate) fn without_turns(id: ActorId, name: &str) -> Self {
        Self { has_turns: false, ..Self::new(id, name, ActorState::Idle) }
    }

    /// The actor `id`, called `name`, without turns of its own, taking in the whole channel: as a
    /// person's frontend.
    ///
    /// # Panics
    /// If `name` is no valid name.
    pub(crate) fn watching(id: ActorId, name: &str) -> Self {
        Self { takes: Takes::Channel, ..Self::without_turns(id, name) }
    }

    /// The actor `id` asleep, called `name`.
    pub(crate) fn sleeping(id: ActorId, name: &str) -> Self {
        Self::new(id, name, ActorState::Sleeping)
    }

    /// Whether it was woken (`Turns::wakeup`) since it was built or put back
    /// to sleep.
    pub(crate) fn woken(&self) -> bool {
        self.woken.load(Ordering::SeqCst)
    }

    /// Puts it back to sleep, as before it was woken.
    pub(crate) fn sleep(&self) {
        self.woken.store(false, Ordering::SeqCst);
    }

    /// Whether its turn was ended (`Turns::cancel`).
    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Actor for StandIn {
    fn id(&self) -> ActorId {
        self.id
    }

    fn name(&self) -> Name {
        self.name.clone()
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |_| true
    }

    async fn run(&self, _rx: Box<dyn EventReceiver>, _tx: Box<dyn EventSender>) -> Result<()> {
        Ok(())
    }

    fn turns(&self) -> Option<&dyn Turns> {
        self.has_turns.then_some(self)
    }

    fn takes(&self) -> Takes {
        self.takes
    }

    fn stop(&self) {}

    fn end(&self) {}
}

/// Where it stands, and what is done to its turns: kept, never carried out.
impl Turns for StandIn {
    fn state(&self) -> ActorState {
        if self.woken() {
            ActorState::Idle
        } else {
            self.state
        }
    }

    fn wakeup(&self) {
        self.woken.store(true, Ordering::SeqCst);
    }

    // It had a turn if a cancel could end its state.
    fn cancel(&self, _: Option<ThreadId>) -> bool {
        self.cancelled.store(true, Ordering::SeqCst);
        self.state().in_turn()
    }

    fn interrupt_tool_call(&self, _: TurnId, _: &str, _: String) -> bool {
        false
    }

    fn turn_under_way(&self, _: ThreadId) -> Option<TurnId> {
        None
    }

    fn answering_in(&self) -> Option<ThreadId> {
        None
    }

    fn retry_turn(&self, _: TurnId) -> bool {
        false
    }
}
