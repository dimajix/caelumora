//! How an actor hears and speaks in its channel (issue 223): what it receives by
//! (`EventReceiver`) and what it sends through (`EventSender`), whatever carries the envelopes.

use anyhow::Error;
use async_trait::async_trait;
use caelumora_domain::actor::{ActorId, Envelope, Pick, Picked};
use caelumora_domain::history::Heard;

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("channel closed")]
    Closed,
    #[error("transport backend: {0}")]
    Backend(String),
    /// The sender may not send it (issue 228): `origin` sent an envelope
    /// that speaks as another.
    #[error("{origin} may not send in the name of another")]
    Refused { origin: ActorId },
}

pub type TransportResult<T> = Result<T, TransportError>;

/// Whether `error` says the receiving end is gone - for an actor's output,
/// that its channel no longer runs. Found through any context added to it.
pub fn is_closed(error: &Error) -> bool {
    matches!(error.downcast_ref::<TransportError>(), Some(TransportError::Closed))
}

/// Transport-agnostic outbound sender.
/// Used by actors to emit events and by channels to route events to actors.
#[async_trait]
pub trait EventSender: Send + Sync {
    /// Send an event, waiting for capacity if the underlying transport is full.
    async fn send(&self, event: Envelope) -> TransportResult<()>;
}

/// What is done with each event looked at, for `EventReceiver::recv_picked` and `try_recv_if`
/// (issues 435, 602). Spelt with its lifetime bound for every reference, so that `async_trait`
/// does not bind it to one lifetime of the future; a closure, so that it may ask what its caller
/// knows.
pub type EventPick<'p> = dyn for<'a> Fn(&'a Envelope) -> Pick + Sync + 'p;

/// What an actor receives by (issue 223): in a channel, its inbox
/// (`channel::inbox`) - a queue of what is delivered live, and behind it the
/// channel's history -, in a test a queue alone. Every method takes from one
/// sequence, in order, nothing twice; where the actor stands in it is
/// `heard`, which it stores with what it took in.
#[async_trait]
pub trait EventReceiver: Send {
    /// The next event, waiting for one; `None` once the input is closed.
    /// Cancel-safe, as a `tokio::select!` branch must be: cancelled, it has
    /// taken nothing.
    async fn recv(&mut self) -> Option<Envelope>;

    /// The next event that `pick` takes or peeks at, waiting for one: taken ahead of what it passes
    /// over, which stays where it is, in order, to be taken next; peeked at, given as a copy and
    /// left where it is, with everything behind it (`Picked`). A search: it passes over whatever it
    /// does not take or peek at, wherever that is - unlike `try_recv_if`, which looks at what is
    /// there already. A pick that stops is not waited past: it answers `None`, as a closed input
    /// does (`Pick::Stop`).
    async fn recv_picked(&mut self, pick: &EventPick<'_>) -> Option<Picked>;

    /// The next event that is there already, without waiting for one to
    /// arrive. `None` says that nothing is there now, not that the input
    /// is closed: that is `recv`'s to tell.
    async fn try_recv(&mut self) -> Option<Envelope>;

    /// The first event that is there already, without waiting, that `pick`
    /// takes or peeks at (issue 431): looked at in order, each event `pick`
    /// passes over stays where it is, to be taken later, and at the first it
    /// stops at nothing is taken - it and everything behind it stay where
    /// they are, in order. What an actor takes in up to the first event that
    /// has to wait; passing over, it takes what may come ahead of what waits
    /// (issue 435), taken ahead as `recv_picked` takes; one it peeks at is
    /// given as a copy, left where it is (`Picked::Peeked`). Named as Rust
    /// names it (`Peekable::next_if`, `Vec::pop_if`): with `pick` taking or
    /// stopping only, it looks at the next event alone - what `recv_picked`,
    /// which searches and waits, is not.
    async fn try_recv_if(&mut self, pick: &EventPick<'_>) -> Option<Picked>;

    /// Where the actor stands in its channel's history (issue 223): what of
    /// it was taken from here so far, in order and ahead. What an actor that
    /// keeps a state stores with what it took in, and what its inbox opens
    /// at when it runs again.
    fn heard(&self) -> Heard;
}
