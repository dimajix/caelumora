//! What the tests of the machinery and of the kinds built on it hear and make their lifecycles by:
//! an event publisher that records what is announced, in order (`Announced`) - for the tests of
//! what a writer announces -, and a lifecycle whose policy permits all (`Lifecycle::permitting`).
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use crate::lifecycle::Lifecycle;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{EventPublisher, GlobalEvent};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::store::Stored;
use caelumora_security::AllowAllPolicy;
use caelumora_store::EntityStore;
use std::mem;
use std::sync::{Arc, Mutex};

/// What was announced, in order, whoever it reaches.
#[derive(Debug, Default)]
pub struct Announced(Mutex<Vec<GlobalEvent>>);

impl Announced {
    /// What was announced since it was last taken, in order.
    pub fn taken(&self) -> Vec<GlobalEvent> {
        mem::take(&mut *self.0.lock().unwrap())
    }
}

impl EventPublisher for Announced {
    fn publish_classified_part(
        &self,
        event: GlobalEvent,
        _attributes: SecurityAttributes,
        _part: Option<SecurityAttributes>,
        _classifications: &[Classification],
    ) {
        self.0.lock().unwrap().push(event);
    }
}

/// What the tests of other crates do with a lifecycle past whoever registers their kinds: make one
/// of a store they opened themselves, for a manager of theirs they make on its own.
impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, announced through `events`, its policy permitting
    /// all - which only `require_creatable` asks -, with nothing kept behind them.
    pub fn permitting(store: &Arc<dyn EntityStore<T>>, events: Arc<dyn EventPublisher>) -> Self {
        Lifecycle::new(store, events, Arc::new(AllowAllPolicy::new()))
    }
}
