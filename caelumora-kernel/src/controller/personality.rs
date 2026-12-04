//! `LivePersonality`: a personality as this instance holds it, shared by the running agents of it
//! (issue 406).

use arc_swap::ArcSwap;
use caelumora_domain::agent::Personality;
use std::sync::Arc;

/// A personality as this instance holds it, shared by the actors of all its agents in all sessions
/// (issue 406), so that every part of the kernel that asks about a running agent's personality -
/// its actors, whether it may run, what it is limited to - is answered alike, without reading the
/// store at every use.
///
/// It is held beside the agent's controller, not by it: an agent's
/// personality is fixed with the agent (`Agent::personality_id`), and a
/// different one could make it a different kind of agent with different
/// components, which only a new actor can be.
///
/// The personality is not changed through it: personalities are written to the store directly. What
/// is stored is taken in whenever the `ControllerManager` is asked for it - as an agent of it is
/// resolved to take part, and by the `ProcessReaper` - and from then on holds for every running
/// agent of it; only their components stay as they were built.
#[derive(Debug)]
pub struct LivePersonality {
    personality: ArcSwap<Personality>,
}

impl LivePersonality {
    /// `personality`, as this instance holds it. Made by the
    /// `ControllerManager`, which keeps one per personality.
    pub fn new(personality: Personality) -> Self {
        Self { personality: ArcSwap::from_pointee(personality) }
    }

    /// The personality as it is now: a snapshot, to be read or handed on to an operation - not to
    /// be kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Personality> {
        self.personality.load_full()
    }

    /// Takes over `personality`, as it was read from the store.
    pub(super) fn take_over(&self, personality: Personality) {
        self.personality.store(Arc::new(personality));
    }
}
