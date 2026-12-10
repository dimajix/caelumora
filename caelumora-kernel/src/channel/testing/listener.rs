//! A test actor that tells what is delivered to it (issue 689): for the tests of the channel's run
//! loop and of the tasks it runs, which read what reaches an actor as it reaches it.

use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::actor::Actor;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorId, Envelope};
use caelumora_domain::history::{Heard, Takes};
use caelumora_domain::value::name::Name;
use futures::future;
use std::sync::Arc;
use tokio::sync::{mpsc, Notify};

/// An actor that tells the test what is delivered to it, and ends its task as its inbox closes
/// or as the test tells it to (`Told::stop`) - unless it hangs, which only an abort ends.
#[derive(Debug)]
pub(crate) struct Listener {
    id: ActorId,
    told: mpsc::UnboundedSender<Envelope>,
    stopped: Arc<Notify>,
    hangs: bool,
    heard: Option<Heard>,
    /// How it takes in its channel (`Actor::takes`).
    takes: Takes,
}

/// What the test holds of a `Listener`: what is delivered to it, and how it is told to end its
/// task.
pub(crate) struct Told {
    pub(crate) delivered: mpsc::UnboundedReceiver<Envelope>,
    stopped: Arc<Notify>,
}

impl Told {
    /// Tells its actor to end its task.
    pub(crate) fn stop(&self) {
        self.stopped.notify_one();
    }
}

impl Listener {
    /// The actor `id`, keeping nothing of where it stands, taking in its threads, ending as its
    /// inbox closes, with what the test holds of it.
    pub(crate) fn new(id: ActorId) -> (Self, Told) {
        let (told, delivered) = mpsc::unbounded_channel();
        let stopped = Arc::new(Notify::new());
        let actor = Self {
            id,
            told,
            stopped: Arc::clone(&stopped),
            hangs: false,
            heard: None,
            takes: Takes::Threads,
        };
        (actor, Told { delivered, stopped })
    }

    /// It, taking in the whole channel, as a person's frontend does (`Actor::takes`).
    pub(crate) fn watching(self) -> Self {
        Self { takes: Takes::Channel, ..self }
    }

    /// It, ending only as it is aborted or told to, not as its inbox closes.
    pub(crate) fn hanging(self) -> Self {
        Self { hangs: true, ..self }
    }

    /// It, keeping that it stands at `heard` in the channel's history (`Actor::heard`).
    pub(crate) fn keeping(self, heard: Heard) -> Self {
        Self { heard: Some(heard), ..self }
    }
}

#[async_trait]
impl Actor for Listener {
    fn id(&self) -> ActorId {
        self.id
    }
    fn name(&self) -> Name {
        Name::new("listener").expect("a name")
    }
    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |_| true
    }
    async fn heard(&self) -> Option<Heard> {
        self.heard.clone()
    }

    fn takes(&self) -> Takes {
        self.takes
    }
    async fn run(&self, mut rx: Box<dyn EventReceiver>, _: Box<dyn EventSender>) -> Result<()> {
        loop {
            tokio::select! {
                envelope = rx.recv() => match envelope {
                    Some(envelope) => drop(self.told.send(envelope)),
                    None if self.hangs => future::pending().await,
                    None => return Ok(()),
                },
                () = self.stopped.notified() => return Ok(()),
            }
        }
    }
    fn stop(&self) {}
    fn end(&self) {}
}
