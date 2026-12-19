//! What the tests of the machinery and of the kinds built on it make their lifecycles by and hear
//! announcements through.
//!
//! `Announced` is an event publisher that records what is announced, in order.
//! `Lifecycle::permitting` is a lifecycle whose policy permits all.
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

/// What tests do with a lifecycle past the registration of their kinds: make one of a store they
/// opened themselves, for a manager they make on its own.
impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, announced through `events`, with nothing kept
    /// behind them.
    ///
    /// Its policy permits all; only `require_creatable` asks it.
    pub fn permitting(store: &Arc<dyn EntityStore<T>>, events: Arc<dyn EventPublisher>) -> Self {
        Lifecycle::new(store, events, Arc::new(AllowAllPolicy::new()))
    }
}
