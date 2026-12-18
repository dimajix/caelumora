use async_trait::async_trait;
use caelumora_api::transport::{
    EventPick, EventReceiver, EventSender, TransportError, TransportResult,
};
use caelumora_domain::actor::{ActorId, Envelope, Pick, Picked};
use caelumora_domain::history::Heard;
use std::collections::VecDeque;
use tokio::sync::mpsc;

/// A queue an actor receives from, without a history behind it: for tests
/// of an actor, and for whatever runs an actor outside of a channel. What
/// `recv_picked` and `try_recv_if` pass over it puts aside, to be taken
/// first.
pub struct InMemoryEventReceiver {
    rx: mpsc::Receiver<Envelope>,
    buffer: VecDeque<Envelope>,
    heard: Heard,
}

impl InMemoryEventReceiver {
    pub fn new(rx: mpsc::Receiver<Envelope>) -> Self {
        Self { rx, buffer: VecDeque::new(), heard: Heard::default() }
    }

    /// `event`, taken in order.
    fn took(&mut self, event: Envelope) -> Envelope {
        if let Some(seq) = event.context.position {
            self.heard.took(seq);
        }
        event
    }

    /// The first event `pick` takes, looked at in order: what was put aside first, then what is
    /// queued, which waits in the buffer once it is passed over. Waits for one to arrive if
    /// `wait`; `None` where `pick` stops, and once nothing more comes. One it peeks at is given as
    /// a copy, left where it is.
    async fn next(&mut self, wait: bool, pick: &EventPick<'_>) -> Option<Picked> {
        let mut at = 0;
        loop {
            if at == self.buffer.len() {
                let event = match wait {
                    true => self.rx.recv().await?,
                    false => self.rx.try_recv().ok()?,
                };
                self.buffer.push_back(event);
            }
            match pick(&self.buffer[at]) {
                Pick::Take => break,
                Pick::PassOver => at += 1,
                Pick::Stop => return None,
                Pick::Peek => return Some(Picked::Peeked(self.buffer[at].clone())),
            }
        }
        let event = self.buffer.remove(at)?;
        // Ahead of what it put aside, if anything is; in order otherwise.
        let taken = match (at, event.context.position) {
            (0, _) => self.took(event),
            (_, Some(seq)) => {
                self.heard.took_ahead(seq);
                event
            }
            (_, None) => event,
        };
        Some(Picked::Taken(taken))
    }
}

#[async_trait]
impl EventReceiver for InMemoryEventReceiver {
    async fn recv(&mut self) -> Option<Envelope> {
        let event = match self.buffer.pop_front() {
            Some(event) => event,
            None => self.rx.recv().await?,
        };
        Some(self.took(event))
    }

    async fn recv_picked(&mut self, pick: &EventPick<'_>) -> Option<Picked> {
        self.next(true, pick).await
    }

    async fn try_recv(&mut self) -> Option<Envelope> {
        let event = self.buffer.pop_front().or_else(|| self.rx.try_recv().ok())?;
        Some(self.took(event))
    }

    async fn try_recv_if(&mut self, pick: &EventPick<'_>) -> Option<Picked> {
        self.next(false, pick).await
    }

    fn heard(&self) -> Heard {
        self.heard.clone()
    }
}

pub struct InMemoryEventSender {
    tx: mpsc::Sender<Envelope>,
}

impl InMemoryEventSender {
    pub fn new(tx: mpsc::Sender<Envelope>) -> Self {
        Self { tx }
    }
}

#[async_trait]
impl EventSender for InMemoryEventSender {
    async fn send(&self, event: Envelope) -> TransportResult<()> {
        self.tx.send(event).await.map_err(|_| TransportError::Closed)
    }
}

/// The sender an actor of a channel is given (issue 228): it passes on
/// only what speaks as the actor it is for (`speaks_as`) and refuses
/// anything else, so that the channel need not take the sender an
/// envelope names on trust. A refusal is a bug of the actor, and logged as
/// an error.
pub struct OriginEventSender {
    origin: ActorId,
    inner: Box<dyn EventSender>,
}

impl OriginEventSender {
    pub fn new(origin: ActorId, inner: Box<dyn EventSender>) -> Self {
        Self { origin, inner }
    }

    /// Whether `event` speaks as the actor: it names the actor as its
    /// sender, and so does every message it carries. Who asked it, the
    /// initiator, may be someone else: an agent answers whoever asked it
    /// (issue 255). A message given, not said - what an agent was given, what a delegate gives to
    /// read (issue 557) - is no message the event carries (`ActorEvent::messages`): whose it is
    /// the channel asks as it admits it.
    fn speaks_as(&self, event: &Envelope) -> bool {
        event.context.sender_id == self.origin
            && event.event.messages().iter().all(|m| m.sender_id == self.origin)
    }

    fn admits(&self, event: &Envelope) -> TransportResult<()> {
        if self.speaks_as(event) {
            return Ok(());
        }
        tracing::error!(
            "Refused {}: sent by {} in the name of another",
            event.describe(),
            self.origin
        );
        Err(TransportError::Refused { origin: self.origin })
    }
}

#[async_trait]
impl EventSender for OriginEventSender {
    async fn send(&self, event: Envelope) -> TransportResult<()> {
        self.admits(&event)?;
        self.inner.send(event).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::{ActorEvent, EventContext, RequestReason};
    use caelumora_domain::chain::Position;
    use caelumora_domain::work::TurnId;

    fn envelope(event: ActorEvent) -> Envelope {
        Envelope::new(EventContext::default(), event)
    }

    /// `event`, delivered as the entry at the position `seq`.
    fn at(seq: u64, event: ActorEvent) -> Envelope {
        Envelope::new(
            EventContext { position: Some(Position::new(seq)), ..EventContext::default() },
            event,
        )
    }

    #[tokio::test]
    async fn try_recv_takes_what_was_put_aside_before_what_is_queued_and_never_waits() {
        let (tx, rx) = mpsc::channel(4);
        let mut receiver = InMemoryEventReceiver::new(rx);
        assert!(receiver.try_recv().await.is_none(), "nothing queued, nothing waited for");

        tx.try_send(at(0, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }))
            .expect("room");
        tx.try_send(at(
            1,
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: Vec::new(),
                deferred: false,
            },
        ))
        .expect("room");
        tx.try_send(envelope(ActorEvent::ResponseStarted { turn_id: TurnId::new() }))
            .expect("room");
        // Puts the request aside while it takes what it waits for.
        receiver
            .recv_picked(&|e| match e.event {
                ActorEvent::TurnFinished { .. } => Pick::Take,
                _ => Pick::PassOver,
            })
            .await
            .expect("queued");
        assert!(
            receiver.heard().has(Position::new(1)) && receiver.heard().next() == Position::START,
            "taken ahead of what it put aside"
        );

        let mut kinds = Vec::new();
        while let Some(event) = receiver.try_recv().await {
            kinds.push(event.event.kind());
        }
        assert_eq!(
            kinds,
            ["ResponseRequested", "ResponseStarted"],
            "what was put aside first, then what is queued"
        );
        assert_eq!(
            receiver.heard(),
            Heard::at(Position::new(2)),
            "everything up to the last taken"
        );

        drop(tx);
        assert!(receiver.try_recv().await.is_none(), "nothing either once the input is closed");
    }

    #[tokio::test]
    async fn try_recv_if_takes_the_next_event_only_if_it_fulfils_the_predicate_and_leaves_it_otherwise(
    ) {
        let (tx, rx) = mpsc::channel(4);
        let mut receiver = InMemoryEventReceiver::new(rx);
        let requested = |e: &Envelope| {
            if matches!(e.event, ActorEvent::ResponseRequested { .. }) {
                Pick::Take
            } else {
                Pick::Stop
            }
        };
        assert!(
            receiver.try_recv_if(&requested).await.is_none(),
            "nothing queued, nothing waited for"
        );

        tx.try_send(envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }))
            .expect("room");
        tx.try_send(envelope(ActorEvent::ResponseStarted { turn_id: TurnId::new() }))
            .expect("room");
        tx.try_send(envelope(ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }))
            .expect("room");

        assert!(receiver.try_recv_if(&requested).await.is_some(), "the next event fulfils it");
        assert!(
            receiver.try_recv_if(&requested).await.is_none(),
            "the next one does not, and nothing behind it is looked at"
        );
        assert!(receiver.try_recv_if(&requested).await.is_none(), "and stays the next one");

        let mut kinds = Vec::new();
        while let Some(event) = receiver.try_recv().await {
            kinds.push(event.event.kind());
        }
        assert_eq!(kinds, ["ResponseStarted", "ResponseRequested"], "what it left, in order");
    }

    /// Issue 435: what is passed over stays where it is, what is taken
    /// past it is taken ahead, and nothing past a stop is taken.
    #[tokio::test]
    async fn try_recv_if_takes_past_what_it_passes_over_and_never_past_a_stop() {
        let (tx, rx) = mpsc::channel(8);
        let mut receiver = InMemoryEventReceiver::new(rx);
        let requests_past_starts = |e: &Envelope| match e.event {
            ActorEvent::ResponseRequested { .. } => Pick::Take,
            ActorEvent::ResponseStarted { .. } => Pick::PassOver,
            _ => Pick::Stop,
        };
        let started = || ActorEvent::ResponseStarted { turn_id: TurnId::new() };
        for (seq, event) in [
            (0, started()),
            (1, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
            (2, started()),
            (3, ActorEvent::WakeupRequested),
            (4, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned }),
        ] {
            tx.try_send(at(seq, event)).expect("room");
        }

        let taken = receiver.try_recv_if(&requests_past_starts).await.and_then(Picked::taken);
        let taken = taken.expect("past what it passes over");
        assert_eq!(taken.context.position, Some(Position::new(1)));
        assert!(receiver.try_recv_if(&requests_past_starts).await.is_none(), "never past a stop");
        assert!(
            receiver.heard().has(Position::new(1)) && !receiver.heard().has(Position::new(0)),
            "taken ahead of what it passed over"
        );

        let mut left = Vec::new();
        while let Some(event) = receiver.try_recv().await {
            left.push(event.context.position.map(|seq| seq.get()));
        }
        assert_eq!(left, [Some(0), Some(2), Some(3), Some(4)], "the rest, in order");
        assert_eq!(receiver.heard(), Heard::at(Position::new(5)));
    }

    /// What it takes first of what it put aside is taken in order, not ahead: nothing it put aside
    /// lies before it.
    #[tokio::test]
    async fn what_is_taken_first_of_what_was_put_aside_is_taken_in_order() {
        let (tx, rx) = mpsc::channel(4);
        let mut receiver = InMemoryEventReceiver::new(rx);
        // Past where it stands, so that taking in order and taking ahead differ.
        tx.try_send(at(3, ActorEvent::WakeupRequested)).expect("room");
        tx.try_send(at(5, ActorEvent::ResponseStarted { turn_id: TurnId::new() })).expect("room");
        assert!(receiver.try_recv_if(&|_| Pick::PassOver).await.is_none(), "both put aside");
        let woken = |e: &Envelope| match e.event {
            ActorEvent::WakeupRequested => Pick::Take,
            _ => Pick::PassOver,
        };
        receiver.recv_picked(&woken).await.expect("the first put aside");
        assert_eq!(receiver.heard().next(), Position::new(4), "taken in order");
    }

    /// Issue 690: what is peeked at is given as a copy and stays where it is, with what is behind
    /// it, and where the actor stands is unchanged - put aside, as queued.
    #[tokio::test]
    async fn what_is_peeked_at_stays_where_it_is() {
        let (tx, rx) = mpsc::channel(8);
        let mut receiver = InMemoryEventReceiver::new(rx);
        for seq in 0..4 {
            tx.try_send(at(seq, ActorEvent::WakeupRequested)).expect("room");
        }
        let peek_at = |at: u64| {
            move |e: &Envelope| match e.context.position {
                Some(seq) if seq == Position::new(at) => Pick::Peek,
                _ => Pick::PassOver,
            }
        };
        let peeked = |picked: Option<Picked>| match picked {
            Some(Picked::Peeked(e)) => e.context.position,
            other => panic!("peeked at, not {other:?}"),
        };
        assert_eq!(peeked(receiver.try_recv_if(&peek_at(2)).await), Some(Position::new(2)));
        assert_eq!(peeked(receiver.recv_picked(&peek_at(2)).await), Some(Position::new(2)));
        assert_eq!(receiver.heard(), Heard::default(), "nothing taken");
        let mut left = Vec::new();
        while let Some(event) = receiver.try_recv().await {
            left.push(event.context.position.map(|seq| seq.get()));
        }
        assert_eq!(left, [Some(0), Some(1), Some(2), Some(3)], "all of it, in order");
    }

    #[tokio::test]
    async fn an_actor_s_sender_passes_on_only_what_speaks_as_the_actor() {
        use caelumora_domain::agent::AgentId;
        let (tx, mut rx) = mpsc::channel(4);
        let agent = ActorId::Agent(AgentId::new());
        let sender = OriginEventSender::new(agent, Box::new(InMemoryEventSender::new(tx)));
        let as_actor = |sender_id: ActorId| {
            Envelope::new(
                EventContext { sender_id, ..EventContext::default() },
                ActorEvent::ResponseStarted { turn_id: TurnId::new() },
            )
        };
        let someone = ActorId::System;

        assert!(
            matches!(
                sender.send(as_actor(someone)).await,
                Err(TransportError::Refused { origin }) if origin == agent
            ),
            "another's envelope"
        );
        sender.send(as_actor(agent)).await.expect("its own");
        assert_eq!(
            rx.try_recv().map(|e| e.context.sender_id).ok(),
            Some(agent),
            "only its own is passed on"
        );
        assert!(rx.try_recv().is_err());
    }
}
