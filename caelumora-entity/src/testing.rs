//! What the tests of the machinery and of the kinds built on it make their lifecycles by and hear
//! announcements through.
//!
//! It holds:
//!
//! - `Announced`, an event publisher that records what is announced, in order;
//! - `changes_of`, the changes of one entity among what was announced;
//! - `Lifecycle::permitting`, a lifecycle whose policy permits all;
//! - `UniversalHolders`, holders of scopes that hold every scope.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use crate::lifecycle::Lifecycle;
use crate::scoped::ScopeHolders;
use async_trait::async_trait;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{EntityChange, EventPublisher, GlobalEvent};
use caelumora_domain::scope::Scope;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::store::{Address, StoreResult, Stored};
use caelumora_security::{AllowAllPolicy, SecurityContext};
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

/// Holders that hold every scope, for the tests of a kind whose scopes are not what they are about.
#[derive(Debug)]
pub struct UniversalHolders;

#[async_trait]
impl ScopeHolders for UniversalHolders {
    async fn require_held(&self, _: &SecurityContext, _: &Scope) -> StoreResult<()> {
        Ok(())
    }
}
