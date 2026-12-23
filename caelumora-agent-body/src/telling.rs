//! What an agent tells its channel as it works (issue 667): the events of what it did, gathered in
//! the order it did it and sent once the state they follow from is stored (issues 65, 405), so that
//! whoever reacts to one reads the state as it left the agent.

use anyhow::{Context, Result};
use caelumora_api::actor::Answering;
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::{ActorEvent, Envelope};

/// The events an agent is to tell its channel, each in the context it is told in, in order.
#[derive(Debug, Default)]
pub struct Telling {
    envelopes: Vec<Envelope>,
}

impl Telling {
    /// Tells `event` in the context `answering`, after what was told before.
    pub fn tell(&mut self, answering: &Answering, event: ActorEvent) {
        self.envelopes.push(answering.envelope(event));
    }

    /// Sends what was told, in order, and forgets it. One that cannot be sent costs only itself:
    /// what follows it is still sent.
    ///
    /// # Errors
    /// The first that could not be sent.
    pub async fn send(&mut self, output: &dyn EventSender) -> Result<()> {
        let mut failed = Ok(());
        for envelope in self.envelopes.drain(..) {
            let sender = envelope.context.sender_id;
            let sent = output
                .send(envelope)
                .await
                .with_context(|| format!("actor {sender} failed to send an event"));
            failed = failed.and(sent);
        }
        failed
    }
}

/// What the tests read of a telling past its own API.
#[cfg(any(test, feature = "test-support"))]
impl Telling {
    /// What was told, in order: what the tests of a move check it told.
    pub fn events(&self) -> impl Iterator<Item = &ActorEvent> {
        self.envelopes.iter().map(|envelope| &envelope.event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use caelumora_api::transport::{TransportError, TransportResult};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::work::TurnId;
    use std::sync::Mutex;

    /// A transport that refuses the first envelope sent and keeps the others.
    #[derive(Default)]
    struct RefusesTheFirst(Mutex<Vec<Envelope>>, Mutex<bool>);

    #[async_trait]
    impl EventSender for RefusesTheFirst {
        async fn send(&self, event: Envelope) -> TransportResult<()> {
            let mut refused = self.1.lock().unwrap();
            if !*refused {
                *refused = true;
                return Err(TransportError::Closed);
            }
            self.0.lock().unwrap().push(event);
            Ok(())
        }
    }

    #[tokio::test]
    async fn what_cannot_be_sent_costs_only_itself() {
        let agent = ActorId::Agent(AgentId::new());
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let answering = Answering::own(session, channel, ThreadId::default(), agent, "agent");
        let mut telling = Telling::default();
        let (first, second) = (TurnId::new(), TurnId::new());
        telling.tell(&answering, ActorEvent::ResponseStarted { turn_id: first });
        telling.tell(&answering, ActorEvent::ResponseStarted { turn_id: second });
        let output = RefusesTheFirst::default();
        assert!(telling.send(&output).await.is_err(), "the first is reported");
        let sent: Vec<ActorEvent> = output.0.lock().unwrap().drain(..).map(|e| e.event).collect();
        let started: Vec<TurnId> = sent
            .iter()
            .filter_map(|event| match event {
                ActorEvent::ResponseStarted { turn_id } => Some(*turn_id),
                _ => None,
            })
            .collect();
        assert_eq!((started, sent.len()), (vec![second], 1), "what follows it is sent");
        assert_eq!(telling.events().count(), 0, "and forgotten");
    }
}
