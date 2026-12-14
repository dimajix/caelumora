//! The moderators, as components of a channel (issue 174). A moderator decides whom an event goes
//! to, whom to ask to respond and what to tell of its own - a [`Routing`] - and never what anyone
//! is told (issue 418): the channel delivers by the rule every channel delivers by
//! (`Envelope::recipients`, `Recipients::goes_to`) unless the moderator names whom, and builds
//! every envelope. The built-in one, [`policy_moderator`], asks every agent and every user a
//! message `@`-mentions (issue 649) and leaves whom to ask when nobody was mentioned to its slot, a
//! [`ResponderPolicy`] (issue 44), and whom to ask when the policy could not choose to its own
//! rule (issue 441). The policies are components of their own, one file per kind.

pub mod broadcast_policy;
pub mod mentions_only_policy;
pub mod policy_moderator;
pub mod random_policy;
pub mod round_robin_policy;
pub mod user_driven_policy;

use crate::channel::Admitted;
use crate::component::ComponentRegistry;
use async_trait::async_trait;
use caelumora_api::actor::Actor;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, Envelope, RequestReason};
use caelumora_domain::history::Audience;
use caelumora_domain::message::{Message, MessageId};
use caelumora_security::SecurityContext;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;

/// Decides whom what an actor sends into a thread of a channel, admitted, is delivered to, who is
/// asked to respond, and what it tells of its own - never what anyone is told of an event (issue
/// 418), nor anything of what the channel says itself, which goes where the rule sends it (issue
/// 658): the channel
/// builds every envelope it delivers. A component of the channel, of which it has exactly one
/// (issue 174), built for each of its threads (issue 557); shared like every facet, so it keeps
/// what it changes behind its own lock.
#[async_trait]
pub(crate) trait Moderator: Send + Sync + Debug {
    /// What becomes of `admitted`, sent by an actor and admitted, in its thread: whom it is
    /// delivered to, whom to ask to respond, and what the moderator tells of its own. What a user
    /// sees is what is delivered to their actor (issue 220). It carries the context the channel
    /// admitted it in - its sender's, as the channel built it (issue 516) -, and whether its sender
    /// has turns of its own, as the actor tells (`Actor::turns`).
    async fn route(&self, admitted: &Admitted) -> Routing;
    fn add_actor(&self, actor: Arc<dyn Actor>);
    fn remove_actor(&self, actor: ActorId);
}

/// What a moderator decided of an event (issue 418). The default delivers
/// it as every channel does and asks nobody.
#[derive(Debug, Default)]
pub(crate) struct Routing {
    /// Whom the event is delivered to, as it entered the channel - never
    /// back to its sender, unless the channel announces it in their name.
    /// What its entry in the history records (issue 417).
    pub audience: Audience,
    /// Whom to ask to respond to what the event said, each for the reason their request carries
    /// (issue 439): by a `ResponseRequested` in the event's context, after it, one for each reason
    /// to all asked for it. Each is asked once, for one reason.
    pub ask: BTreeMap<ActorId, RequestReason>,
    /// The message the requests of `ask` ask a response to, which they name (issue 649): the last
    /// heard of what the event said, or what it gave to read; none for a nudge.
    pub message: Option<MessageId>,
    /// How many hops since the last message of a user the requests of
    /// `ask` carry (`EventContext::agent_hops`, issue 45): the moderator
    /// decides the chain, so it counts them.
    pub agent_hops: u32,
    /// What the moderator tells of its own, in the system's name, and to
    /// whom.
    pub notices: Vec<(Vec<ActorId>, Notice)>,
}

/// What a moderator may tell of its own (issue 418) - nothing else: what
/// it decides is whom, not what anyone is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notice {
    /// A chain between agents reached its limit (issue 200): `message` made
    /// no agent respond, not even the agents `not_asked` it mentioned.
    ChainCutOff { message: MessageId, max_agent_hops: u32, not_asked: Vec<ActorId> },
    /// The policy could not choose who responds to `message` (issue 441), and no agent was asked.
    ResponderUndecided { message: MessageId },
    /// `message` mentioned `mentioned` by name, who take no part in the thread: it did not draw
    /// them in (issue 602).
    NotDrawnIn { message: MessageId, mentioned: Vec<ActorId> },
}

impl From<Notice> for ActorEvent {
    fn from(notice: Notice) -> Self {
        match notice {
            Notice::ChainCutOff { message, max_agent_hops, not_asked } => {
                ActorEvent::ChainCutOff { message, max_agent_hops, not_asked }
            }
            Notice::ResponderUndecided { message } => ActorEvent::ResponderUndecided { message },
            Notice::NotDrawnIn { message, mentioned } => {
                ActorEvent::NotDrawnIn { message, mentioned }
            }
        }
    }
}

/// Whom a moderator asks to respond to a message that mentions no agent:
/// the slot of the `policy_moderator`. A channel has exactly one.
#[async_trait]
pub trait ResponderPolicy: Send + Sync + Debug {
    /// The agents of `candidates` to ask to respond to what `event` said - a message, or the
    /// messages of a turn -, by its sender, in `context`, the one the channel admitted it in, in
    /// which whatever the policy asks is asked (issue 516). `messages` is the conversation, the
    /// oldest first: what was heard before, as far as
    /// the moderator keeps it, as it stands (issue 414), and last what `event` said; each names its
    /// sender. The candidates are those taking part that have turns of their own (`Actor::turns`) -
    /// the agents -, awake, that did not say what `event` said, in no particular order, as they are
    /// described to everyone in the channel (issue 403).
    ///
    /// # Errors
    /// `Undecided` if the policy could not choose (issue 441), saying why without anything that was
    /// said - whom to ask then is the moderator's to decide.
    async fn choose(
        &self,
        event: &Envelope,
        context: &SecurityContext,
        messages: &[Message],
        candidates: Vec<ActorDescription>,
    ) -> Result<Vec<ActorId>, Undecided>;
}

/// Why a `ResponderPolicy` could not choose whom to ask (issue 441): its words for the log, at
/// `warn!`, which no participant is told - so they hold nothing of what was said.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Undecided(pub String);

/// Registers the moderator and policy kinds with `registry`, and the
/// moderator and its policy as facets of which a channel has exactly one,
/// with their default kinds.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.single::<dyn Moderator>(Some(policy_moderator::POLICY_MODERATOR_KIND))?;
    registry.single::<dyn ResponderPolicy>(Some(round_robin_policy::ROUND_ROBIN_POLICY_KIND))?;

    broadcast_policy::register(registry)?;
    mentions_only_policy::register(registry)?;
    policy_moderator::register(registry)?;
    random_policy::register(registry)?;
    round_robin_policy::register(registry)?;
    user_driven_policy::register(registry)?;
    Ok(())
}
