//! What the tests of the machinery and of the kinds built on it make their lifecycles by and hear
//! announcements through.
//!
//! It holds:
//!
//! - `Announced`, an event publisher that records what is announced, in order;
//! - `changes_of`, the changes of one entity among what was announced;
//! - `eventually`, which waits for what a task of its own brings about;
//! - `Lifecycle::permitting`, a lifecycle whose policy permits all.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use crate::lifecycle::Lifecycle;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{EntityChange, EventPublisher, GlobalEvent};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::store::{Address, Stored};
use caelumora_security::AllowAllPolicy;
use caelumora_store::EntityStore;
use std::mem;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time;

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

/// The changes of the entity of kind `T` at `address` among `announced`, in order.
pub fn changes_of<T: Stored>(announced: &[GlobalEvent], address: &Address<T>) -> Vec<EntityChange>
where
    Address<T>: PartialEq,
{
    let about = |event: &GlobalEvent| match event.about::<T>() {
        Some((at, change)) if &at == address => Some(change.clone()),
        _ => None,
    };
    announced.iter().filter_map(about).collect()
}

/// Waits until `done` holds, for what a task of its own brings about, such as a controller that
/// follows a change.
///
/// # Panics
/// If it does not hold within two seconds, saying `what` was waited for.
#[expect(clippy::panic, reason = "test code: what fails here fails the test that runs it")]
pub async fn eventually(done: impl Fn() -> bool, what: &str) {
    let waited = async {
        while !done() {
            time::sleep(Duration::from_millis(5)).await;
        }
    };
    if time::timeout(Duration::from_secs(2), waited).await.is_err() {
        panic!("not in time: {what}");
    }
}

/// What tests do with a lifecycle past the registration of their kinds: make one of a store they
/// opened themselves, for a manager they make on its own.
impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, announced through `events`, with no dependents.
    ///
    /// Its policy permits all, asked by `require_creatable` and by its controllers' documents.
    pub fn permitting(store: &Arc<dyn EntityStore<T>>, events: Arc<dyn EventPublisher>) -> Self {
        Lifecycle::new(store, events, Arc::new(AllowAllPolicy::new()))
    }
}
